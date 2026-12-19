// A small visible cue on the page while Agent HQ reads it, so a read never happens silently. The
// service worker's `look` and `changes` messages reach this script too; it only shows the cue in
// the top frame. The cue lives in a closed shadow root, ignores the pointer, never reads or changes
// the page's own content, and is gone about two seconds after the last read.
(() => {
  if (globalThis.__hqCue || window !== window.top) {
    return;
  }
  globalThis.__hqCue = true;

  const SHOW_MS = 2200;
  const BLUE = "#00adee";
  let host = null;
  let timer = null;

  function build() {
    const el = document.createElement("agent-hq-cue");
    const root = el.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = `
      :host { all: initial; position: fixed; inset: 0; z-index: 2147483647; pointer-events: none; }
      .frame { position: fixed; inset: 0; box-shadow: inset 0 0 0 2px ${BLUE}; opacity: 0.85; }
      .pill { position: fixed; top: 12px; right: 12px; display: flex; align-items: center; gap: 8px;
        padding: 6px 12px 6px 10px; border-radius: 999px; background: #0a0a0f; color: #fff;
        font: 600 12px/1 system-ui, sans-serif; box-shadow: 0 2px 10px rgba(0, 0, 0, 0.35); }
      .dot { width: 8px; height: 8px; border-radius: 50%; background: ${BLUE}; }
      @media (prefers-reduced-motion: no-preference) {
        .dot { animation: pulse 1s ease-in-out infinite; }
        @keyframes pulse { 50% { opacity: 0.35; } }
      }`;
    const frame = document.createElement("div");
    frame.className = "frame";
    const pill = document.createElement("div");
    pill.className = "pill";
    const dot = document.createElement("span");
    dot.className = "dot";
    const label = document.createElement("span");
    label.textContent = "Agent HQ is reading this page";
    pill.append(dot, label);
    root.append(style, frame, pill);
    return el;
  }

  function hide() {
    timer = null;
    host?.remove();
    host = null;
  }

  function show() {
    try {
      if (!host) {
        host = build();
        (document.documentElement ?? document.body).appendChild(host);
      }
      clearTimeout(timer);
      timer = setTimeout(hide, SHOW_MS);
    } catch (err) {
      // A page that blocks the cue must never get in the way of a read.
      host = null;
    }
  }

  chrome.runtime.onMessage.addListener((msg) => {
    if (msg?.hq === "look" || msg?.hq === "changes") {
      show();
    }
    return false;
  });
})();
