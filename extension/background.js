/* hex-meet-mute background page.

   The helper holds each /poll request until the desired microphone state
   changes (long poll, up to ~700 ms). That removes every timer from this page,
   which matters: Firefox throttles timers in background pages to about one
   second, and a throttled poll is a second of leaked audio.

   Before every poll the content script is asked for the live microphone state,
   so the helper always reconciles against the DOM and never against a cache. */
"use strict";

const CFG = globalThis.HEX_MEET_MUTE_CONFIG;
const CMD = { muted: "mute", unmuted: "unmute" };
const LOST_MS = 4000;
const BACKOFF_MS = 300;

const tabs = new Map(); // tabId -> { inCall, muted, diag, updatedAt }
let desired = "none";
let lostSince = 0;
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

/// Sends a command to the content script. On a tab opened before this add-on
/// loaded, the script is injected first: reloading the tab would drop a call.
async function ask(tabId, cmd) {
  try {
    const reply = await browser.tabs.sendMessage(tabId, { cmd: cmd });
    remember(tabId, reply);
    return reply;
  } catch (error) {
    const text = String(error && error.message ? error.message : error);
    if (!/Receiving end does not exist|Could not establish connection/i.test(text)) return null;
    try {
      await browser.tabs.executeScript(tabId, { file: "meet.js" });
      const reply = await browser.tabs.sendMessage(tabId, { cmd: cmd });
      remember(tabId, reply);
      return reply;
    } catch (injectError) {
      return null;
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
    /* query failed; the poll loop injects on demand */
  }
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function pollOnce() {
  let tabId = pickCallTab();
  let state = tabId === null ? null : await ask(tabId, "state");
  if (!state) {
    tabId = pickCallTab();
    state = tabId === null ? null : tabs.get(tabId);
  }

  const params = new URLSearchParams({
    token: CFG.token,
    inCall: state && state.inCall ? "1" : "0",
    muted: state && state.muted !== null ? (state.muted ? "1" : "0") : "",
  });
  if (state && state.diag) params.set("diag", state.diag);

  const response = await fetch(`http://127.0.0.1:${CFG.port}/poll?${params.toString()}`, {
    cache: "no-store",
  });
  if (!response.ok) throw new Error(`http ${response.status}`);
  const body = await response.json();
  desired = body.desired || "none";

  if (tabId !== null && CMD[desired]) {
    await ask(tabId, CMD[desired]);
  }
}

async function loop() {
  for (;;) {
    try {
      await pollOnce();
      lostSince = 0;
    } catch (error) {
      if (!lostSince) lostSince = Date.now();
      if (Date.now() - lostSince > LOST_MS && desired === "muted") {
        /* The helper is gone: never leave a microphone muted on its behalf. */
        const tabId = pickCallTab();
        if (tabId !== null && Date.now() - lastUnmute > LOST_MS) {
          lastUnmute = Date.now();
          desired = "none";
          await ask(tabId, "unmute");
        }
      }
      await sleep(BACKOFF_MS);
    }
  }
}

primeTabs();
loop();
