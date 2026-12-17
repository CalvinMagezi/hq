// Agent HQ page reader, injected in every frame. Answers `look` and `changes` from the service
// worker with a compact text outline of the page: `[eN] role "name"` lines for things a person
// can use, plain text lines for what they read. It never reads cookies, never emits a password's
// value and keeps element handles in a WeakMap, so the page cannot see or forge them.
(() => {
  if (globalThis.__hqReader) {
    return;
  }

  const MAX_LINES = 3000;
  const MAX_LINE_CHARS = 300;
  const MAX_NAME_CHARS = 80;
  const MAX_VALUE_CHARS = 60;
  const SKIP_TAGS = new Set([
    "SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "HEAD", "META", "LINK", "IFRAME", "FRAME",
    "SVG", "CANVAS", "OBJECT", "EMBED",
  ]);
  const INTERACTIVE_ROLES = new Set([
    "link", "button", "textbox", "searchbox", "checkbox", "radio", "combobox", "slider",
    "switch", "tab", "menuitem", "option", "spinbutton",
  ]);
  const BUTTON_INPUTS = new Set(["button", "submit", "reset", "image"]);
  const DIALOG_SELECTOR = "dialog[open],[role=dialog],[role=alertdialog],[aria-modal=true]";

  const ids = new WeakMap();
  let nextId = 1;
  // The last read of this frame: what `changes` compares against. It is only valid for the same
  // scope, query and address, so a different one starts over instead of reporting a bogus delta.
  let baseline = null;

  function refOf(el, prefix) {
    let n = ids.get(el);
    if (!n) {
      n = nextId++;
      ids.set(el, n);
    }
    return `[${prefix}e${n}]`;
  }

  function clip(text, max) {
    const flat = text.replace(/\s+/g, " ").trim();
    return flat.length > max ? `${flat.slice(0, max)}...` : flat;
  }

  function visible(el) {
    if (el.getAttribute("aria-hidden") === "true" || el.hidden) {
      return false;
    }
    // A `display: contents` wrapper has no box, but its children do.
    if (getComputedStyle(el).display === "contents") {
      return true;
    }
    if (typeof el.checkVisibility === "function") {
      return el.checkVisibility({ checkVisibilityCSS: true });
    }
    const style = getComputedStyle(el);
    return style.display !== "none" && style.visibility !== "hidden";
  }

  function roleOf(el) {
    const explicit = el.getAttribute("role");
    if (explicit) {
      return explicit.split(" ")[0];
    }
    const tag = el.tagName;
    if (tag === "A") return el.hasAttribute("href") ? "link" : null;
    if (tag === "BUTTON" || tag === "SUMMARY") return "button";
    if (tag === "SELECT") return "combobox";
    if (tag === "TEXTAREA") return "textbox";
    if (tag === "INPUT") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "hidden") return null;
      if (type === "checkbox" || type === "radio") return type;
      if (type === "range") return "slider";
      if (BUTTON_INPUTS.has(type)) return "button";
      return type === "search" ? "searchbox" : "textbox";
    }
    if (el.isContentEditable && el.parentElement && !el.parentElement.isContentEditable) {
      return "textbox";
    }
    if (/^H[1-6]$/.test(tag)) return "heading";
    return null;
  }

  function labelledBy(el) {
    const refs = (el.getAttribute("aria-labelledby") || "").split(/\s+/).filter(Boolean);
    return refs
      .map((id) => document.getElementById(id)?.textContent || "")
      .join(" ");
  }

  function nameOf(el) {
    const direct =
      el.getAttribute("aria-label") ||
      labelledBy(el) ||
      (el.labels && el.labels[0]?.textContent) ||
      el.getAttribute("alt") ||
      "";
    if (direct.trim()) {
      return clip(direct, MAX_NAME_CHARS);
    }
    const tag = el.tagName;
    if (tag === "INPUT" && BUTTON_INPUTS.has((el.type || "").toLowerCase())) {
      return clip(el.value || "", MAX_NAME_CHARS);
    }
    const text = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" ? "" : el.textContent || "";
    return clip(
      text || el.getAttribute("title") || el.getAttribute("placeholder") || "",
      MAX_NAME_CHARS,
    );
  }

  function stateOf(el, role) {
    const bits = [];
    if (el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password") {
      bits.push("password, value withheld");
    } else if (role === "textbox" || role === "searchbox" || role === "combobox") {
      const value = el.isContentEditable ? el.textContent : el.value;
      if (value) bits.push(`value="${clip(String(value), MAX_VALUE_CHARS)}"`);
    }
    if (role === "checkbox" || role === "radio" || role === "switch") {
      bits.push(el.checked || el.getAttribute("aria-checked") === "true" ? "checked" : "unchecked");
    }
    if (el.disabled || el.getAttribute("aria-disabled") === "true") bits.push("disabled");
    if (el === document.activeElement) bits.push("focused");
    return bits.length ? ` (${bits.join(", ")})` : "";
  }

  function scopeRoot(scope) {
    if (!scope) {
      return document.body || document.documentElement;
    }
    if (scope === "dialog") {
      const open = [...document.querySelectorAll(DIALOG_SELECTOR)].filter(visible);
      return open.length ? open[open.length - 1] : null;
    }
    if (scope === "main") {
      return document.querySelector("main,[role=main]") || document.body;
    }
    if (scope === "form") {
      return (
        document.activeElement?.closest?.("form") ||
        [...document.forms].find(visible) ||
        null
      );
    }
    return null;
  }

  // `query` keeps only matching lines and is applied before the budget, so a match deep in a long
  // page is found rather than cut off with the rest of the page.
  function collect(root, prefix, budget, query) {
    const needle = query ? query.toLowerCase() : "";
    const lines = [];
    let chars = 0;
    let truncated = false;

    function push(line) {
      if (needle && !line.toLowerCase().includes(needle)) {
        return true;
      }
      if (lines.length >= MAX_LINES || chars + line.length > budget) {
        truncated = true;
        return false;
      }
      const clipped = line.length > MAX_LINE_CHARS ? `${line.slice(0, MAX_LINE_CHARS)}...` : line;
      lines.push(clipped);
      chars += clipped.length + 1;
      return true;
    }

    function walk(node) {
      if (truncated) return;
      if (node.nodeType === Node.TEXT_NODE) {
        const text = clip(node.textContent || "", MAX_LINE_CHARS);
        if (text) push(`text "${text}"`);
        return;
      }
      if (node.nodeType !== Node.ELEMENT_NODE || SKIP_TAGS.has(node.tagName.toUpperCase())) {
        return;
      }
      if (!visible(node)) return;
      const role = roleOf(node);
      if (role === "heading") {
        const level = node.tagName.length === 2 ? node.tagName[1] : "";
        push(`${refOf(node, prefix)} heading${level} "${clip(node.textContent || "", MAX_NAME_CHARS)}"`);
        return;
      }
      if (role && INTERACTIVE_ROLES.has(role)) {
        push(`${refOf(node, prefix)} ${role} "${nameOf(node)}"${stateOf(node, role)}`);
        return;
      }
      if (node.shadowRoot) {
        for (const child of node.shadowRoot.childNodes) walk(child);
      }
      for (const child of node.childNodes) walk(child);
    }

    for (const child of root.childNodes) walk(child);
    return { lines, truncated };
  }

  function snapshot(msg) {
    const root = scopeRoot(msg.scope);
    const head = { url: location.href, title: clip(document.title || "", MAX_NAME_CHARS) };
    if (!root) {
      return { ...head, found: false, lines: [] };
    }
    const { lines, truncated } = collect(root, msg.prefix || "", msg.max_chars || 12000, msg.query);
    return { ...head, found: true, lines, truncated };
  }

  function keyOf(msg, snap) {
    return JSON.stringify([msg.scope || "", msg.query || "", snap.url]);
  }

  function diff(oldLines, newLines) {
    const counts = new Map();
    for (const l of oldLines) counts.set(l, (counts.get(l) || 0) + 1);
    const added = [];
    for (const l of newLines) {
      const left = counts.get(l) || 0;
      if (left > 0) counts.set(l, left - 1);
      else added.push(l);
    }
    const removed = [];
    for (const [l, n] of counts) for (let i = 0; i < n; i++) removed.push(l);
    return { added, removed };
  }

  function look(msg) {
    const snap = snapshot(msg);
    baseline = { key: keyOf(msg, snap), lines: snap.lines };
    return snap;
  }

  function changes(msg) {
    const snap = snapshot(msg);
    const before = baseline;
    const key = keyOf(msg, snap);
    baseline = { key, lines: snap.lines };
    if (before === null || before.key !== key) {
      return { ...snap, first: true, added: [], removed: [] };
    }
    const { added, removed } = diff(before.lines, snap.lines);
    return {
      url: snap.url,
      title: snap.title,
      found: snap.found,
      truncated: snap.truncated,
      first: false,
      added,
      removed,
    };
  }

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.hq === "hello") {
      sendResponse({ ok: true });
    } else if (msg?.hq === "look") {
      sendResponse(look(msg));
    } else if (msg?.hq === "changes") {
      sendResponse(changes(msg));
    }
    return false;
  });

  globalThis.__hqReader = true;
})();
