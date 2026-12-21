/* hex-meet-mute background page: polls the local helper and enforces the
   desired Meet microphone state on the in-call tab. */
"use strict";

const CFG = globalThis.HEX_MEET_MUTE_CONFIG;
const POLL_MS = 120;
const LOST_MS = 4000;

const tabs = new Map(); // tabId -> { inCall, muted, updatedAt }
const mutedByHelper = new Set(); // tabs whose microphone this helper muted
const inFlight = new Set();
let desired = "none";
let lostSince = 0;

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

async function sendCommand(tabId, cmd) {
  if (inFlight.has(tabId)) return;
  inFlight.add(tabId);
  try {
    await browser.tabs.sendMessage(tabId, { cmd });
  } catch (error) {
    /* tab closed, navigated away, or content script not ready */
  } finally {
    inFlight.delete(tabId);
  }
}

async function apply(tabId, want) {
  const state = tabs.get(tabId);
  if (!state || !state.inCall) return;
  if (want === "muted" && state.muted === false) await sendCommand(tabId, "mute");
  if (want === "unmuted" && state.muted === true) await sendCommand(tabId, "unmute");
}

browser.runtime.onMessage.addListener((message, sender) => {
  if (!message || message.type !== "state" || !sender.tab) return;
  const tabId = sender.tab.id;
  const muted = message.muted === undefined ? null : message.muted;
  tabs.set(tabId, { inCall: !!message.inCall, muted: muted, updatedAt: Date.now() });
  if (muted === false) mutedByHelper.delete(tabId);
  else if (muted === true && desired === "muted") mutedByHelper.add(tabId);
});

browser.tabs.onRemoved.addListener((tabId) => {
  tabs.delete(tabId);
  mutedByHelper.delete(tabId);
});

async function primeTabs() {
  try {
    const open = await browser.tabs.query({ url: "https://meet.google.com/*" });
    for (const tab of open) await sendCommand(tab.id, "state");
  } catch (error) {
    /* query failed; content scripts will report on their own */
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
  try {
    const response = await fetch(`http://127.0.0.1:${CFG.port}/poll?${params.toString()}`, { cache: "no-store" });
    if (!response.ok) throw new Error(`http ${response.status}`);
    const body = await response.json();
    desired = body.desired || "none";
    lostSince = 0;
    if (state) {
      if (desired === "muted" && state.muted === true) mutedByHelper.add(tabId);
      await apply(tabId, desired);
    }
  } catch (error) {
    if (!lostSince) lostSince = Date.now();
    if (Date.now() - lostSince > LOST_MS) {
      /* The helper is gone: never leave a microphone muted on its behalf. */
      desired = "none";
      for (const id of Array.from(mutedByHelper)) {
        mutedByHelper.delete(id);
        const state2 = tabs.get(id);
        if (state2 && state2.inCall && state2.muted === true) await sendCommand(id, "unmute");
      }
    }
  } finally {
    setTimeout(pollLoop, POLL_MS);
  }
}

primeTabs();
pollLoop();
