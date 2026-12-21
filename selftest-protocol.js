/* Protocol test for the add-on: loads extension/meet.js against a tiny DOM stub
   and extension/background.js against stub browser APIs, then checks the
   messages between them. Catches a mismatch like the helper's "muted" state
   being forwarded to a content script that expects "mute". */
"use strict";

const fs = require("fs");
const path = require("path");

let failures = 0;
function check(name, ok) {
  console.log((ok ? "ok   " : "FAIL ") + name);
  if (!ok) failures += 1;
}

function loadContent(attribute, label) {
  const button = {
    attrs: { "data-is-muted": attribute, "aria-label": label },
    textContent: "",
    clicks: 0,
    getAttribute(name) {
      return Object.prototype.hasOwnProperty.call(this.attrs, name) ? this.attrs[name] : null;
    },
    dispatchEvent() {},
    click() {
      this.clicks += 1;
      const current = this.attrs["data-is-muted"];
      if (current === "true") this.attrs["data-is-muted"] = "false";
      else if (current === "false") this.attrs["data-is-muted"] = "true";
    },
  };
  const listeners = [];
  global.window = {};
  global.location = { pathname: "/abc-defg-hij" };
  global.document = {
    documentElement: {},
    querySelectorAll(selector) {
      if (selector.indexOf("[data-is-muted]") !== -1) return attribute === null ? [] : [button];
      return [button];
    },
  };
  global.MutationObserver = class {
    observe() {}
  };
  global.setInterval = () => 0;
  global.PointerEvent = class {};
  global.MouseEvent = class {};
  global.browser = {
    runtime: {
      onMessage: { addListener: (fn) => listeners.push(fn) },
      sendMessage: () => {},
    },
  };
  new Function(fs.readFileSync(path.join(__dirname, "extension/meet.js"), "utf8"))();
  return { button, listener: listeners[0] };
}

const content = [
  ["unmuted button + mute command clicks once", "false", "Desactivar micrófono", "mute", 1, true],
  ["muted button + mute command does not click", "true", "Activar micrófono", "mute", 0, true],
  ["muted button + unmute command clicks once", "true", "Activar micrófono", "unmute", 1, false],
  ["unmuted button + unmute command does not click", "false", "Desactivar micrófono", "unmute", 0, false],
  ["state command never clicks", "false", "Desactivar micrófono", "state", 0, false],
];

for (const [name, attribute, label, cmd, expectedClicks, expectedMuted] of content) {
  const { button, listener } = loadContent(attribute, label);
  const reply = listener({ cmd: cmd });
  check(name, button.clicks === expectedClicks && reply && reply.muted === expectedMuted);
}

{
  const { button, listener } = loadContent("weird", "Micrófono");
  const reply = listener({ cmd: "mute" });
  check("an unreadable button is never clicked and reports a diagnostic",
    button.clicks === 0 && reply.muted === null && /unreadable/i.test(reply.diag));
}

async function loadBackground(desired) {
  const sent = [];
  const tabState = { inCall: true, muted: false };
  global.HEX_MEET_MUTE_CONFIG = { port: 8799, token: "test-token" };
  let rounds = 0;
  global.setTimeout = (fn) => {
    if (rounds >= 3) return 0; // let the poll loop park instead of spinning
    rounds += 1;
    setImmediate(fn);
    return rounds;
  };
  let calls = 0;
  global.fetch = async () => {
    calls += 1;
    if (calls > 4) throw new Error("stop the loop");
    return { ok: true, json: async () => ({ desired: desired }) };
  };
  global.browser = {
    runtime: { onMessage: { addListener: () => {} } },
    tabs: {
      query: async () => [{ id: 7 }],
      sendMessage: async (tabId, message) => {
        sent.push(message.cmd);
        if (message.cmd === "mute") tabState.muted = true;
        if (message.cmd === "unmute") tabState.muted = false;
        return Object.assign({ inCall: true, diag: "" }, tabState);
      },
      executeScript: async () => {},
      onRemoved: { addListener: () => {} },
    },
  };
  new Function(fs.readFileSync(path.join(__dirname, "extension/background.js"), "utf8"))();
  for (let tick = 0; tick < 20; tick += 1) await new Promise((resolve) => setImmediate(resolve));
  return sent;
}

(async () => {
  const muted = await loadBackground("muted");
  check("desired=muted reaches the content script as the mute command", muted.includes("mute") && !muted.includes("muted"));
  const unmuted = await loadBackground("unmuted");
  check("desired=unmuted reaches the content script as the unmute command", unmuted.includes("unmute"));
  const none = await loadBackground("none");
  check("desired=none only reads the state", none.every((cmd) => cmd === "state"));
  console.log();
  console.log(failures === 0 ? "protocol ok" : `protocol failures=${failures}`);
  process.exit(failures === 0 ? 0 : 1);
})();
