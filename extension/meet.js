/* hex-meet-mute content script for meet.google.com: reads the live microphone
   button state and clicks it when the background page asks. Every command is
   answered with the freshly read state, so the background never acts on a
   cached value. */
(function () {
  "use strict";
  if (window.__hexMeetMuteLoaded) return;
  window.__hexMeetMuteLoaded = true;

  const MIC = /micr[oó]fono|microphone/i;
  const CAM = /c[áa]mara|camera|videocall/i;
  let lastReport = 0;
  let lastClick = 0;
  let lastClickWant = null;

  function labelOf(el) {
    return [
      el.getAttribute("aria-label"),
      el.getAttribute("data-tooltip"),
      el.getAttribute("data-tooltip-id"),
      el.getAttribute("data-title"),
      el.textContent,
    ]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
  }

  function findMicButton() {
    const marked = document.querySelectorAll("[data-is-muted]");
    for (const el of marked) {
      const label = labelOf(el);
      if (MIC.test(label) && !CAM.test(label)) return el;
    }
    const labelled = document.querySelectorAll("button[aria-label], [role='button'][aria-label]");
    for (const el of labelled) {
      const label = labelOf(el);
      if (MIC.test(label) && !CAM.test(label)) return el;
    }
    return null;
  }

  function readState() {
    const button = findMicButton();
    if (!button) {
      const inCall = /^\/[a-z]{3}-[a-z]{4}-[a-z]{3}/.test(location.pathname);
      return { inCall: inCall, muted: null, diag: inCall ? "call without a microphone button" : "" };
    }
    const attr = button.getAttribute("data-is-muted");
    let muted = null;
    if (attr === "true") muted = true;
    else if (attr === "false") muted = false;
    if (muted === null) {
      const label = labelOf(button);
      if (/(^|\W)(activar|turn on|unmute)\b/.test(label)) muted = true;
      else if (/(^|\W)(desactivar|turn off|mute)\b/.test(label)) muted = false;
    }
    const diag = muted === null ? `unreadable microphone button: ${labelOf(button).slice(0, 80)}` : "";
    return { inCall: true, muted: muted, diag: diag };
  }

  function report() {
    lastReport = Date.now();
    try {
      browser.runtime.sendMessage(Object.assign({ type: "state" }, readState()));
    } catch (error) {
      /* extension reloading */
    }
  }

  function clickButton(button) {
    const options = { bubbles: true, cancelable: true, view: window };
    try {
      button.dispatchEvent(new PointerEvent("pointerdown", options));
      button.dispatchEvent(new MouseEvent("mousedown", options));
      button.dispatchEvent(new PointerEvent("pointerup", options));
      button.dispatchEvent(new MouseEvent("mouseup", options));
    } catch (error) {
      /* older engines: plain click is enough */
    }
    button.click();
  }

  /// Enforces one state and answers with the state read right after the click.
  /// An unreadable button is never clicked: without knowing the current state a
  /// click could unmute a muted call, so it is reported as a diagnostic instead.
  function enforce(want) {
    const before = readState();
    if (!before.inCall || before.muted === null) return before;
    if (before.muted === want) return before;
    const button = findMicButton();
    if (!button) return Object.assign({}, before, { diag: `no microphone button for ${want}` });
    if (lastClickWant === want && Date.now() - lastClick < 1500) {
      return Object.assign({}, before, {
        diag: `click for ${want} had no effect (still muted=${before.muted})`,
      });
    }
    lastClick = Date.now();
    lastClickWant = want;
    clickButton(button);
    report();
    return readState();
  }

  browser.runtime.onMessage.addListener(function (message) {
    if (!message || !message.cmd) return undefined;
    if (message.cmd === "mute") return enforce(true);
    if (message.cmd === "unmute") return enforce(false);
    return readState();
  });

  // Meet updates the button in place; report out-of-band changes (someone
  // muting by hand) without depending on timers, which Firefox throttles in
  // background tabs.
  const observer = new MutationObserver(function () {
    if (Date.now() - lastReport < 400) return;
    report();
  });
  observer.observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["data-is-muted", "aria-label"],
  });

  report();
  setInterval(report, 3000);
})();
