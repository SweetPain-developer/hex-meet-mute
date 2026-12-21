/* hex-meet-mute background page: polls the local helper and enforces the
   desired Meet microphone state on the in-call tab.

   The desired state is enforced by asking the content script, which reads the
   live microphone button every time; the cached tab state is only what the
   helper is told. A stale cache can therefore delay nothing but the report. */
"use strict";

const CFG = globalThis.HEX_MEET_MUTE_CONFIG;
const POLL_MS = 100;
const ENFORCE_MS = 300;
const LOST_MS = 4000;

const tabs = new Map(); // tabId -> { inCall, muted, diag, updatedAt }
let desired = "none";
let lostSince = 0;
let lastEnforce = 0;
let lastUnmute = 0;

function pickCallTab() {
  let best = null;
  let bestAt = 0;
  for (const [id, state] of tabs) {
    if (state && state.inCall && state.updatedAt >= bestAt) {
      best = id;
      bestAt = state.updatedAt;
    }
  }
  return best;
}

function remember(tabId, reply) {
  if (!reply) return;
  tabs.set(tabId, {
    inCall: !!reply.inCall,
    muted: reply.muted === undefined ? null : reply.muted,
    diag: reply.diag || "",
    updatedAt: Date.now(),
  });
}

async function ask(tabId, cmd) {
  try {
    remember(tabId, await browser.tabs.sendMessage(tabId, { cmd: cmd }));
  } catch (error) {
    const text = String(error && error.message ? error.message : error);
    if (!/Receiving end does not exist|Could not establish connection/i.test(text)) return;
    /* The tab was open before this add-on loaded: inject the content script
       instead of asking for a reload, which would drop a live call. */
    try {
      await browser.tabs.executeScript(tabId, { file: "meet.js" });
      remember(tabId, await browser.tabs.sendMessage(tabId, { cmd: cmd }));
    } catch (injectError) {
      /* not a Meet tab we can reach */
    }
  }
}

browser.runtime.onMessage.addListener((message, sender) => {
  if (!message || message.type !== "state" || !sender.tab) return;
  remember(sender.tab.id, message);
});

browser.tabs.onRemoved.addListener((tabId) => {
  tabs.delete(tabId);
});

async function primeTabs() {
  try {
    const open = await browser.tabs.query({ url: "https://meet.google.com/*" });
    for (const tab of open) await ask(tab.id, "state");
  } catch (error) {
    /* query failed; content scripts report on their own */
  }
}

async function pollLoop() {
  const tabId = pickCallTab();
  const state = tabId === null ? null : tabs.get(tabId);
  const params = new URLSearchParams({
    token: CFG.token,
    inCall: state ? "1" : "0",
    muted: state && state.muted !== null ? (state.muted ? "1" : "0") : "",
  });
  if (state && state.diag) params.set("diag", state.diag);

  try {
    const response = await fetch(`http://127.0.0.1:${CFG.port}/poll?${params.toString()}`, { cache: "no-store" });
    if (!response.ok) throw new Error(`http ${response.status}`);
    const body = await response.json();
    desired = body.desired || "none";
    lostSince = 0;

    if (tabId !== null && desired !== "none" && Date.now() - lastEnforce >= ENFORCE_MS) {
      lastEnforce = Date.now();
      await ask(tabId, desired);
    }
  } catch (error) {
    if (!lostSince) lostSince = Date.now();
    if (Date.now() - lostSince > LOST_MS && desired === "muted") {
      /* The helper is gone: never leave a microphone muted on its behalf. */
      const id = pickCallTab();
      if (id !== null && Date.now() - lastUnmute > LOST_MS) {
        lastUnmute = Date.now();
        desired = "none";
        await ask(id, "unmute");
      }
    }
  } finally {
    setTimeout(pollLoop, POLL_MS);
  }
}

primeTabs();
pollLoop();
