/* hex-meet-mute content script for meet.google.com: reads the microphone
   button state and clicks it when the background page asks. */
(function () {
  "use strict";

  const MIC = /micr[oó]fono|microphone/i;
  const CAM = /c[áa]mara|camera|videocall/i;
  let lastKey = "";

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
    if (!button) return { inCall: false, muted: null };
    const attr = button.getAttribute("data-is-muted");
    let muted = null;
    if (attr === "true") muted = true;
    else if (attr === "false") muted = false;
    if (muted === null) {
      const label = labelOf(button);
      if (/(^|\W)(activar|turn on|unmute)\b/.test(label)) muted = true;
      else if (/(^|\W)(desactivar|turn off|mute)\b/.test(label)) muted = false;
    }
    return { inCall: true, muted: muted };
  }

  function report(force) {
    const state = readState();
    const key = `${state.inCall}|${state.muted}`;
    if (!force && key === lastKey) return;
    lastKey = key;
    try {
      browser.runtime.sendMessage(Object.assign({ type: "state" }, state));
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

  function apply(want) {
    const state = readState();
    if (!state.inCall) {
      report(true);
      return;
    }
    const wrong = (want === "muted" && state.muted !== true) || (want === "unmuted" && state.muted !== false);
    if (wrong) {
      const button = findMicButton();
      if (button) clickButton(button);
    }
    report(true);
    setTimeout(function () { report(true); }, 350);
    setTimeout(function () { report(true); }, 900);
  }

  browser.runtime.onMessage.addListener(function (message) {
    if (!message || !message.cmd) return undefined;
    if (message.cmd === "mute") apply("muted");
    else if (message.cmd === "unmute") apply("unmuted");
    else if (message.cmd === "state") report(true);
    return undefined;
  });

  let pending = null;
  const observer = new MutationObserver(function () {
    if (pending) return;
    pending = setTimeout(function () {
      pending = null;
      report(false);
    }, 300);
  });
  observer.observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeFilter: ["data-is-muted", "aria-label"],
  });

  report(true);
  setInterval(function () { report(true); }, 3000);
})();
