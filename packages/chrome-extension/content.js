// Agent HQ page reader, injected in every frame. Answers `look` and `changes` from the service
// worker with a compact text outline of the page: `[eN] role "name"` lines for things a person
// can use, plain text lines for what they read. It never reads cookies, never emits a password's
// value and keeps element handles in a WeakMap, so the page cannot see or forge them. It also
// performs the Tier A acting steps (`act`): plain DOM events and value setters, no debugger. A
// saved login is typed here too (`secret_fill`), after this script has looked at the field, the
// frame and where the form sends.
(() => {
  if (globalThis.__hqReader) {
    return;
  }

  const MAX_LINES = 3000;
  const MAX_LINE_CHARS = 300;
  const MAX_NAME_CHARS = 80;
  const MAX_VALUE_CHARS = 60;
  const MAX_HREF_CHARS = 200;
  const MAX_OPTIONS = 20;
  const MAX_READERS = 16;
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

  const ACT_MAX_DIFF = 30;
  const ACT_MAX_LIVE = 5;
  const ACT_LIVE_CHARS = 200;
  const ACT_BUDGET = 20000;
  const LIVE_SELECTOR =
    `${DIALOG_SELECTOR},[role=alert],[role=status],[aria-live=assertive],[aria-live=polite]`;
  // A control that spends money, deletes or sends something: the owner approves these one by one.
  const RISKY_NAME =
    /\b(pay|buy|purchase|place order|order now|checkout|delete|remove|erase|transfer|send money|confirm|unsubscribe|deactivate|close account)\b/i;

  const SUBMIT_TYPES = new Set(["submit", "image"]);

  const ids = new WeakMap();
  const byNumber = new Map();
  // Fields filled from a saved login. Their value is never read back, whatever the page turns
  // the field into, for as long as this document lives. Page script cannot see either list.
  const filled = new WeakSet();
  const filledRefs = [];
  // Numbers start somewhere new in every document. A code from the page before this one then
  // names nothing, instead of whatever element happens to sit at the same count now.
  const born = typeof performance === "object" ? Math.floor(performance.timeOrigin ?? 0) : 0;
  let nextId = (born % 997) * 1000 + 1;
  // Each reader's last read of this frame: what its `changes` compares against. It is only valid
  // for the same scope, query and address, so a different one starts over instead of reporting a
  // bogus delta. One per reader, so two agents on a page do not eat each other's changes.
  const baselines = new Map();

  function refOf(el, prefix) {
    let n = ids.get(el);
    if (!n) {
      n = nextId++;
      ids.set(el, n);
      byNumber.set(n, new WeakRef(el));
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

  // What names a control that shows no words: the picture or icon inside it.
  function innerName(el) {
    const inner = el.querySelector?.("img[alt]:not([alt='']),[aria-label]");
    return inner?.getAttribute("aria-label") || inner?.getAttribute("alt") || "";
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
      text.trim() || el.getAttribute("title") || el.getAttribute("placeholder") || innerName(el),
      MAX_NAME_CHARS,
    );
  }

  function stateOf(el, role) {
    const bits = [];
    if (filled.has(el)) {
      bits.push("filled from a saved login, value withheld");
    } else if (el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password") {
      bits.push("password, value withheld");
    } else if (credentialFieldReason(el) || literalRefusal(el)) {
      // The fields a screenshot masks: a password shown as plain text, a card, a code, a key.
      if (el.value) bits.push("card, code or password, value withheld");
    } else if (role === "textbox" || role === "searchbox" || role === "combobox") {
      // A drop-down says the words of its choice, which is what `select` takes too.
      const chosen = el.tagName === "SELECT" ? el.selectedOptions?.[0]?.textContent : null;
      const value = chosen || (el.isContentEditable ? el.textContent : el.value);
      if (value) bits.push(`value="${clip(String(value), MAX_VALUE_CHARS)}"`);
    }
    if (role === "checkbox" || role === "radio" || role === "switch") {
      bits.push(isOn(el) ? "checked" : "unchecked");
    }
    const aria = (name) => el.getAttribute(name);
    if (aria("aria-expanded")) bits.push(aria("aria-expanded") === "true" ? "expanded" : "collapsed");
    if (aria("aria-pressed") === "true") bits.push("pressed");
    if (aria("aria-selected") === "true") bits.push("selected");
    if (aria("aria-current") && aria("aria-current") !== "false") bits.push("current");
    if (el.required || aria("aria-required") === "true") bits.push("required");
    if (aria("aria-invalid") === "true" || matches(el, ":user-invalid")) bits.push("invalid");
    if (el.readOnly) bits.push("read-only");
    if (el.disabled || aria("aria-disabled") === "true") bits.push("disabled");
    if (INTERACTIVE_ROLES.has(role) && !nameOf(el)) {
      const hook = aria("data-testid") || aria("name") || el.id;
      if (hook) bits.push(`id="${clip(String(hook), MAX_VALUE_CHARS)}"`);
    }
    if (el === document.activeElement) bits.push("focused");
    return bits.length ? ` (${bits.join(", ")})` : "";
  }

  // Whether `el` matches a selector, including the states `:disabled` covers for a whole fieldset.
  function matches(el, selector) {
    try {
      return el.matches?.(selector) === true;
    } catch (_) {
      return false;
    }
  }

  // A native box, or a component that acts as one, says so itself; a drawn one says so in ARIA.
  function isOn(el) {
    if (typeof el.checked === "boolean") return el.checked;
    return el.getAttribute("aria-checked") === "true" || el.getAttribute("aria-pressed") === "true";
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
  // `skip` passes over that many kept lines first, which is how a long page is read in parts.
  function collect(root, prefix, budget, query, { skip = 0, links = false } = {}) {
    const needle = query ? query.toLowerCase() : "";
    const lines = [];
    let chars = 0;
    let skipped = 0;
    let truncated = false;

    function push(line) {
      if (needle && !line.toLowerCase().includes(needle)) {
        return true;
      }
      if (skipped < skip) {
        skipped += 1;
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
        const to = links && role === "link" && webLink(node);
        const address = to ? ` -> ${clip(to.href, MAX_HREF_CHARS)}` : "";
        push(`${refOf(node, prefix)} ${role} "${nameOf(node)}"${stateOf(node, role)}${address}`);
        return;
      }
      // A dialog is marked at both ends, so it is plain what is on top and what is behind it.
      const dialog = role === "dialog" || role === "alertdialog" || isDialog(node);
      if (dialog) {
        const title = node.getAttribute("aria-label") || labelledBy(node);
        push(`dialog "${clip(title, MAX_NAME_CHARS)}" open`);
      }
      walkInside(node);
      if (dialog) push("end of dialog");
    }

    function walkInside(node) {
      if (node.shadowRoot) {
        for (const child of node.shadowRoot.childNodes) walk(child);
      }
      for (const child of node.childNodes) walk(child);
    }

    for (const child of root.childNodes) walk(child);
    return { lines, truncated, skipped };
  }

  function isDialog(el) {
    return (el.tagName === "DIALOG" && el.hasAttribute("open")) || el.getAttribute("aria-modal") === "true";
  }

  function snapshot(msg) {
    const root = scopeRoot(msg.scope);
    const head = { url: location.href, title: clip(document.title || "", MAX_NAME_CHARS) };
    if (!root) {
      return { ...head, found: false, lines: [] };
    }
    const budget = msg.max_chars || 12000;
    const read = collect(root, msg.prefix || "", budget, msg.query, { skip: msg.from, links: msg.links });
    return { ...head, found: true, ...read };
  }

  function keyOf(msg, snap) {
    return JSON.stringify([msg.scope || "", msg.query || "", Boolean(msg.links), snap.url]);
  }

  // Swaps in this read as the reader's baseline and hands back the one before.
  function remember(msg, snap) {
    const reader = msg.reader || "";
    const before = baselines.get(reader);
    baselines.set(reader, { key: keyOf(msg, snap), lines: snap.lines });
    if (baselines.size > MAX_READERS) baselines.delete(baselines.keys().next().value);
    return before;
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
    // A later part of a page is not what `changes` should compare the whole page with.
    if (!msg.from) remember(msg, snap);
    return snap;
  }

  function changes(msg) {
    const snap = snapshot(msg);
    const before = remember(msg, snap);
    if (before === undefined || before.key !== keyOf(msg, snap)) {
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

  // ---- Tier A acting -------------------------------------------------------------------------

  function resolve(ref) {
    const n = Number(String(ref || "").replace(/^e/, ""));
    const el = byNumber.get(n)?.deref();
    return el && el.isConnected !== false ? el : null;
  }

  function isPassword(el) {
    return el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password";
  }

  // Fields that take a card, a code or a secret. Matched on what the page declares (autocomplete
  // tokens first, then name, id, placeholder and label), because a page can switch a field's type
  // or hide its purpose behind type=text.
  const CREDENTIAL_AUTOCOMPLETE = /(^|\s)(cc-[a-z-]+|current-password|new-password|one-time-code)(\s|$)/i;
  const CREDENTIAL_FIELD_NAME =
    /card.?n(um|o)|cvv|cvc|csc|security.?code|iban|routing.?n|account.?n(um|o)|\bssn\b|social.?security|pass(word|code|wd)|\botp\b|\bpin\b|secret|api.?key|token/i;

  // Every label a control has: label[for], a wrapping label and aria-labelledby. A page can hide a
  // card field's purpose from its own attributes and say it only in a label.
  function labelText(el) {
    const own = el.labels ? [...el.labels].map((l) => l.textContent || "") : [];
    const wrapping = el.closest?.("label")?.textContent || "";
    const byFor = el.id ? document.querySelector?.(`label[for="${el.id}"]`)?.textContent || "" : "";
    return [...own, wrapping, byFor, labelledBy(el)].join(" ");
  }

  function credentialFieldReason(el) {
    const typed = el.tagName === "INPUT" || el.tagName === "TEXTAREA";
    if (!typed) return null;
    if (CREDENTIAL_AUTOCOMPLETE.test(el.getAttribute?.("autocomplete") || "")) return "card or credential field";
    return CREDENTIAL_FIELD_NAME.test(declaredText(el)) ? "card or credential field" : null;
  }

  function declaredText(el) {
    return [el.name, el.id, el.placeholder, el.getAttribute?.("aria-label"), labelText(el)]
      .filter(Boolean)
      .join(" ");
  }

  // What HQ never types as text, whatever a card said: a password goes in only from a saved
  // login (`fill_secret`), and a one-time code, PIN or card number only from the owner's hands.
  const PASSWORD_AUTOCOMPLETE = /(^|\s)(current-password|new-password)(\s|$)/i;
  const OWNER_ONLY_AUTOCOMPLETE = /(^|\s)(cc-[a-z-]+|one-time-code)(\s|$)/i;
  const PASSWORD_NAME = /pass(word|code|wd)/i;
  const OWNER_ONLY_NAME = /card.?n(um|o)|cvv|cvc|csc|security.?code|\botp\b|\bpin\b/i;
  const NOT_TYPED_INTO = new Set(["checkbox", "radio", "button", "submit", "reset", "image", "file", "range", "color"]);

  function literalRefusal(el) {
    if (!el || (el.tagName !== "INPUT" && el.tagName !== "TEXTAREA")) return null;
    if (el.tagName === "INPUT" && NOT_TYPED_INTO.has((el.type || "").toLowerCase())) return null;
    const auto = el.getAttribute?.("autocomplete") || "";
    const declared = declaredText(el);
    if (OWNER_ONLY_AUTOCOMPLETE.test(auto) || OWNER_ONLY_NAME.test(declared)) {
      return "HQ does not type a one-time code, PIN or card number: the owner types it themselves";
    }
    if (isPassword(el) || PASSWORD_AUTOCOMPLETE.test(auto) || PASSWORD_NAME.test(declared)) {
      return "HQ never types a password as text: use a `fill_secret` step with a saved login";
    }
    return null;
  }

  // Why this control needs the owner's own card, or null. Password fields and controls named like a
  // payment or a deletion are never driven on the strength of a grant alone.
  function sensitiveReason(el) {
    if (!el) return null;
    if (isPassword(el)) return "password field";
    const credential = credentialFieldReason(el);
    if (credential) return credential;
    const role = roleOf(el);
    if (role === "button" || role === "link") {
      return RISKY_NAME.test(nameOf(el)) ? `control named "${nameOf(el)}"` : null;
    }
    return null;
  }

  // Enter in a field submits its form through the form's submit buttons, so any of them named
  // like a payment or a deletion makes the keystroke as risky as clicking that button.
  function submitRisk(el) {
    const form = el?.form || el?.closest?.("form");
    if (!form?.querySelectorAll) return null;
    for (const c of form.querySelectorAll("button, input")) {
      const type = (c.getAttribute("type") || (c.tagName === "BUTTON" ? "submit" : "")).toLowerCase();
      if (!SUBMIT_TYPES.has(type)) continue;
      const name = nameOf(c);
      if (RISKY_NAME.test(name)) return `form whose submit control is named "${name}"`;
    }
    return null;
  }

  function rectOf(el) {
    const r = el.getBoundingClientRect ? el.getBoundingClientRect() : null;
    return r || { left: 0, top: 0, width: 1, height: 1 };
  }

  function center(el) {
    const r = rectOf(el);
    return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), w: r.width, h: r.height };
  }

  // Covered or collapsed controls are not worth a synthetic click: the debugger path can aim at pixels.
  function actionable(el) {
    const { x, y, w, h } = center(el);
    if (w <= 0 || h <= 0) return false;
    const top = typeof document.elementFromPoint === "function" ? document.elementFromPoint(x, y) : el;
    return !top || top === el || el.contains?.(top) === true;
  }

  function fire(el, type, init = {}) {
    const Ctor = type.startsWith("pointer") && typeof PointerEvent === "function" ? PointerEvent : MouseEvent;
    el.dispatchEvent(new Ctor(type, { bubbles: true, cancelable: true, composed: true, view: window, ...init }));
  }

  function setValue(el, text) {
    el.focus?.();
    if (el.isContentEditable) {
      document.execCommand("selectAll");
      document.execCommand("insertText", false, text);
      return;
    }
    nativeSet(el, text);
  }

  // Through the element's own setter, so a framework that watches the property still hears it.
  function nativeSet(el, text) {
    const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, "value").set.call(el, text);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  }

  function optionNames(el) {
    const names = [...(el.options || [])].map((o) => `"${clip(o.textContent || o.value, MAX_VALUE_CHARS)}"`);
    const more = names.length - MAX_OPTIONS;
    return names.slice(0, MAX_OPTIONS).join(", ") + (more > 0 ? ` and ${more} more` : "");
  }

  function chooseOption(el, wanted) {
    const want = String(wanted).trim().toLowerCase();
    const option = [...(el.options || [])].find(
      (o) => o.value.toLowerCase() === want || (o.textContent || "").trim().toLowerCase() === want,
    );
    if (!option) return false;
    el.value = option.value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  }

  // "Control+K", "Meta+Enter", "Shift+Tab": the key, and what is held down with it.
  const MODIFIERS = {
    control: "ctrlKey", ctrl: "ctrlKey", meta: "metaKey", cmd: "metaKey", command: "metaKey",
    alt: "altKey", option: "altKey", shift: "shiftKey",
  };

  function parseKey(text) {
    const parts = String(text).split("+");
    const held = { ctrlKey: false, metaKey: false, altKey: false, shiftKey: false };
    let at = 0;
    while (at < parts.length - 1 && Object.hasOwn(MODIFIERS, parts[at].toLowerCase())) {
      held[MODIFIERS[parts[at++].toLowerCase()]] = true;
    }
    return { key: parts.slice(at).join("+"), held };
  }

  // The clipboard is the owner's: it can hold a password copied a moment ago.
  function usesClipboard({ key, held }) {
    const command = held.ctrlKey || held.metaKey;
    if (command && /^[cvx]$/i.test(key)) return true;
    return key === "Insert" && (command || held.shiftKey);
  }

  function pressKey(target, combo) {
    const { key, held } = parseKey(combo);
    const code = /^[a-z]$/i.test(key) ? `Key${key.toUpperCase()}` : /^\d$/.test(key) ? `Digit${key}` : key;
    const init = { key, code, ...held, bubbles: true, cancelable: true, composed: true };
    const goesOn = target.dispatchEvent(new KeyboardEvent("keydown", init));
    const plain = !Object.values(held).some(Boolean);
    if (key.length === 1 && !held.ctrlKey && !held.metaKey) {
      target.dispatchEvent(new KeyboardEvent("keypress", init));
    }
    // A browser sends a form on Enter only from a one-line field whose page did not take the key.
    const takesLines = target.tagName === "TEXTAREA" || target.isContentEditable;
    if (key === "Enter" && plain && goesOn !== false && !takesLines) target.form?.requestSubmit?.();
    target.dispatchEvent(new KeyboardEvent("keyup", init));
  }

  const fail = (code, message, extra = {}) => ({ ok: false, code, message, ...extra });

  // HQ's own web app marks its pages. Nothing is pressed or typed there through this extension: a
  // browser HQ drives could otherwise answer HQ's own approval cards.
  const HQ_APP_MARK = 'meta[name="agent-hq-app"]';
  const isHqApp = () => Boolean(document.querySelector?.(HQ_APP_MARK));
  const HQ_APP_REFUSAL = "This is HQ's own app. HQ reads it but never presses or types in it: the owner does that.";

  // The web link `el` is, or sits in, or null.
  function webLink(el) {
    const a = el?.closest?.("a[href]") ?? (el?.tagName === "A" && el.href ? el : null);
    return a && /^https?:\/\//i.test(a.href || "") ? a : null;
  }

  function describeCover(top) {
    const role = roleOf(top);
    const name = nameOf(top);
    return `${role || (top.tagName || "element").toLowerCase()}${name ? ` "${clip(name, 60)}"` : ""}`;
  }

  const CHECKABLE_ROLES = new Set(["checkbox", "radio", "switch", "menuitemcheckbox", "menuitemradio"]);
  const PRESSED_KINDS = new Set(["click", "fill", "select", "check", "uncheck"]);

  // Why a step that would look like it worked can do nothing here, or null. A silent "ok" sends
  // an agent on as if the page had changed.
  function wouldDoNothing(step, el, { plain = true } = {}) {
    const settled = (step.kind === "check" && isOn(el)) || (step.kind === "uncheck" && !isOn(el));
    if (!settled && PRESSED_KINDS.has(step.kind) && (el.disabled || matches(el, ":disabled"))) {
      return fail("disabled", "that control is disabled: the page wants something else first");
    }
    if (step.kind === "fill") {
      if (el.readOnly) return fail("read_only", "that field is read-only");
      // Real keystrokes may still reach an editor that draws itself.
      if (plain && el.tagName !== "INPUT" && el.tagName !== "TEXTAREA" && !el.isContentEditable) {
        return fail("wrong_control", `a ${roleOf(el) || "control"} does not take text`);
      }
    }
    if (step.kind === "check" || step.kind === "uncheck") {
      const toggles =
        el.getAttribute("aria-checked") !== null ||
        el.getAttribute("aria-pressed") !== null ||
        (el.tagName !== "INPUT" && typeof el.checked === "boolean");
      if (!toggles && !CHECKABLE_ROLES.has(roleOf(el))) {
        return fail("wrong_control", `a ${roleOf(el) || "control"} has no checked state: use click`);
      }
      if (step.kind === "uncheck" && roleOf(el) === "radio" && isOn(el)) {
        return fail("wrong_control", "a radio button is turned off by choosing another one");
      }
    }
    return null;
  }

  function perform(step, el) {
    switch (step.kind) {
      case "click":
        el.focus?.();
        el.click();
        return { ok: true };
      case "hover":
        for (const t of ["pointerover", "mouseover", "mouseenter", "mousemove"]) fire(el, t);
        return { ok: true };
      case "focus":
        el.focus?.();
        return { ok: true };
      case "select_all":
        el.focus?.();
        el.select?.();
        return { ok: true };
      case "fill":
        if (step.text === undefined) return fail("invalid_params", "fill needs `text`");
        // Focus can turn a field into a password or card field; look again right before writing.
        el.focus?.();
        if (literalRefusal(el)) return fail("literal_refused", literalRefusal(el));
        if (sensitiveReason(el) && step.sensitive !== true) {
          return fail("approval_required", `${sensitiveReason(el)} needs the owner's approval: repeat the step with sensitive: true`);
        }
        setValue(el, step.text);
        return { ok: true };
      case "select":
        if (el.tagName !== "SELECT") {
          return fail("wrong_control", "not a native drop-down: click it, then click the choice `changes` shows");
        }
        return chooseOption(el, step.value ?? step.text ?? "")
          ? { ok: true }
          : fail("option_not_found", `no option matching "${step.value ?? step.text ?? ""}"; there are ${optionNames(el)}`);
      case "check":
      case "uncheck":
        if (isOn(el) !== (step.kind === "check")) el.click();
        return { ok: true };
      default:
        return fail("unsupported_step", `${step.kind} is not a page step`);
    }
  }

  // The part of the page that scrolls `el`: itself, or the nearest thing around it that can.
  function scroller(el) {
    const scrolls = (node) => {
      if (node.scrollHeight <= node.clientHeight && node.scrollWidth <= node.clientWidth) return false;
      const style = getComputedStyle(node);
      return /auto|scroll|overlay/.test(`${style.overflow} ${style.overflowX} ${style.overflowY}`);
    };
    let node = el;
    while (node && node !== document.body && node !== document.documentElement) {
      if (scrolls(node)) return node;
      node = node.parentElement;
    }
    return null;
  }

  // Scrolls, and says so when nothing moved.
  function scrollStep(el, dx, dy) {
    const box = el ? scroller(el) : null;
    const target = box || window;
    const where = () => [box ? box.scrollLeft : window.scrollX, box ? box.scrollTop : window.scrollY].join();
    const before = where();
    target.scrollBy?.({ left: dx, top: dy, behavior: "instant" });
    if ((dx || dy) && where() === before) {
      const why = el
        ? "nothing moved: that part is already at its end"
        : "nothing moved: the page is at its end, or a part inside it scrolls (give the `ref` of something in it)";
      return { ok: true, note: why };
    }
    return { ok: true };
  }

  function act(msg) {
    const step = msg.step || {};
    if (step.kind === "upload") {
      return fail("needs_trusted", "upload runs through the debugger", { retry_trusted: true });
    }
    if (step.kind !== "scroll" && isHqApp()) return fail("hq_own_page", HQ_APP_REFUSAL);
    const keyboard = step.kind === "press";
    const scroll = step.kind === "scroll";
    const el = step.ref ? resolve(step.ref) : keyboard ? document.activeElement : null;
    if (step.ref && !el) return fail("not_found", `no element ${step.ref}: look again, the page changed`);
    if (keyboard && el?.tagName === "IFRAME") {
      return fail("invalid_params", "a frame has the focus: give `press` the ref of a control inside it");
    }
    if (!el && !scroll) return fail("invalid_params", `${step.kind} needs a ref`);
    const combo = keyboard ? parseKey(step.key || "") : null;
    if (combo && usesClipboard(combo)) {
      return fail("blocked", "HQ does not copy or paste: use `fill` with the text");
    }
    const command = combo && (combo.held.ctrlKey || combo.held.metaKey);
    const types = step.kind === "fill" || (keyboard && combo.key.length === 1 && !command);
    if (types && literalRefusal(el)) return fail("literal_refused", literalRefusal(el));
    let risk = sensitiveReason(el);
    if (!risk && combo?.key === "Enter") {
      // In a chat or a mail box this sends, with no button to read the name of.
      risk = command ? "a shortcut that sends what is written" : submitRisk(el);
    }
    if (risk && step.sensitive !== true) {
      return fail("approval_required", `${risk} needs the owner's approval: repeat the step with sensitive: true`);
    }
    if (scroll) return scrollStep(el, step.dx || 0, step.dy || 0);
    if (keyboard) {
      if (step.dry === true) return { ok: true };
      pressKey(el || document.body, step.key || "");
      return { ok: true };
    }
    const idle = wouldDoNothing(step, el);
    if (idle) return idle;
    el.scrollIntoView?.({ block: "center", inline: "center" });
    if ((step.kind === "click" || step.kind === "hover") && !actionable(el)) {
      // A card or preview laid over a plain link: a click on the link's own element goes to that
      // link and nowhere else, so there is nothing to mis-aim.
      const link = step.kind === "click" && webLink(el);
      const { w, h } = center(el);
      if (link && w > 0 && h > 0) {
        el.click();
        return { ok: true, note: "something lay over the link, so the link itself was clicked" };
      }
      return fail("not_actionable", "the element is covered or has no size", { retry_trusted: true });
    }
    return perform(step, el);
  }

  // What is on top at (x, y), looked up in the root `node` lives in, so an element in an open
  // shadow tree is not reported as its host.
  function hitAt(node, x, y) {
    const root = node.getRootNode?.();
    const scope = root && root !== document && typeof root.elementFromPoint === "function" ? root : document;
    return typeof scope.elementFromPoint === "function" ? scope.elementFromPoint(x, y) : null;
  }

  // Whether something other than `el` (or a part of it, or its own label) sits at the point a
  // trusted click would land, such as an overlay: the click would go to that instead.
  function covering(el, { x, y, w, h }) {
    if (w <= 0 || h <= 0) return el;
    const top = hitAt(el, x, y);
    if (!top || top === el || el.contains?.(top) === true) return null;
    if (top.closest?.("label")?.control === el) return null;
    // A click on another part of the same link goes where the link goes.
    const link = webLink(el);
    return link && webLink(top) === link ? null : top;
  }

  function locate(msg) {
    const el = resolve(msg.ref);
    if (!el) return fail("not_found", `no element ${msg.ref}: look again, the page changed`);
    el.scrollIntoView?.({ block: "center", inline: "center" });
    const spot = center(el);
    if (isHqApp()) return fail("hq_own_page", HQ_APP_REFUSAL);
    const idle = msg.kind ? wouldDoNothing({ kind: msg.kind }, el, { plain: false }) : null;
    if (idle) return idle;
    const cover = covering(el, spot);
    const link = webLink(el);
    return {
      ok: true,
      ...spot,
      checked: isOn(el),
      sensitive: sensitiveReason(el),
      covered: cover !== null,
      cover: cover && cover !== el ? describeCover(cover) : undefined,
      href: cover !== null && link ? clip(link.href, MAX_VALUE_CHARS) : undefined,
    };
  }

  // Where a frame sits in this page. The frame is found by its address, so two frames with one
  // address cannot be told apart: that is refused, never guessed. With a point inside the frame
  // (px, py) it also says whether something in this page covers that point.
  function iframeRect(msg) {
    const found = [...document.querySelectorAll("iframe,frame")].filter((f) => f.src === msg.url);
    if (!found.length) return fail("not_found", "no frame with that address");
    if (found.length > 1) {
      return fail("ambiguous_frame", "more than one frame has that address, so a click inside one cannot be aimed safely");
    }
    const frame = found[0];
    const r = rectOf(frame);
    const x = Math.round(r.left + (frame.clientLeft || 0));
    const y = Math.round(r.top + (frame.clientTop || 0));
    let hidden = false;
    if (Number.isFinite(msg.px) && Number.isFinite(msg.py)) {
      const top = hitAt(frame, x + msg.px, y + msg.py);
      hidden = Boolean(top) && top !== frame;
    }
    return { ok: true, x, y, covered: hidden };
  }

  // The file input an upload was approved for, held here rather than marked on the page. The
  // debugger asks this script's own world for the element itself, so nothing the page does to
  // its document can point the files somewhere else.
  const uploads = new Map();
  function isFileInput(el) {
    return Boolean(el) && el.tagName === "INPUT" && (el.type || "").toLowerCase() === "file";
  }
  function holdUpload(msg) {
    const el = resolve(msg.ref);
    if (!isFileInput(el)) return fail("not_file_input", `${msg.ref} is not a file input`);
    uploads.set(msg.token, el);
    return { ok: true };
  }
  function dropUpload(msg) {
    uploads.delete(msg.token);
    return { ok: true };
  }
  globalThis.__hqUpload = (token) => {
    const el = uploads.get(token);
    return isFileInput(el) && el.isConnected ? el : null;
  };

  // ---- Saved logins ---------------------------------------------------------------------------

  const USERNAME_TYPES = new Set(["text", "email", "tel"]);

  // Read through the prototype: a form control named `action` or `getAttribute` must not stand
  // in for the form's own.
  function attribute(node, name) {
    return typeof Element === "function"
      ? Element.prototype.getAttribute.call(node, name)
      : node.getAttribute(name);
  }

  // Why the field's form would send what is typed somewhere this login is not saved for. Every
  // submit control's own `formaction` counts. An empty action is the document's own address, and
  // `javascript:` sends nowhere.
  function formLeaves(el, allow) {
    const form = el.form;
    if (!form) return null;
    const targets = [attribute(form, "action")];
    const root = el.getRootNode?.() ?? document;
    for (const c of root.querySelectorAll("button, input")) {
      if (c.form !== form || !SUBMIT_TYPES.has((c.type || "").toLowerCase())) continue;
      const override = attribute(c, "formaction");
      if (override !== null) targets.push(override);
    }
    for (const target of targets) {
      let url;
      try {
        url = target ? new URL(target, el.baseURI || location.href) : new URL(location.href);
      } catch (_) {
        return "where the form sends cannot be read";
      }
      if (url.protocol !== "javascript:" && !allow.includes(url.origin)) {
        return `the form sends to ${url.origin}, which is not one of this login's sites`;
      }
    }
    return null;
  }

  // Why a saved login's `field` may not be typed into `el` right now.
  function wrongTarget(el, field, allow) {
    if (!allow.includes(location.origin)) {
      return ["origin_mismatch", "that field is in a page or frame on a site this login is not saved for"];
    }
    const type = el.tagName === "INPUT" ? (el.type || "text").toLowerCase() : "";
    const fits =
      field === "password"
        ? type === "password"
        : field === "username" && USERNAME_TYPES.has(type) && !credentialFieldReason(el);
    if (!fits) return ["wrong_field", `that control does not take a saved ${field === "password" ? "password" : "username"}`];
    if (el.disabled || el.readOnly || !visible(el)) return ["wrong_field", "that field is hidden or cannot be typed into"];
    const leaves = formLeaves(el, allow);
    return leaves ? ["form_leaves_site", leaves] : null;
  }

  // Types one value of a saved login. The check and the write happen here together, on the
  // approved element, so focus moving elsewhere cannot carry the value with it. No message here
  // ever holds the value.
  function secretFill(msg) {
    const el = resolve(msg.ref);
    if (!el) return fail("not_found", `no element ${msg.ref}: look again, the page changed`);
    const allow = Array.isArray(msg.allow) ? msg.allow : [];
    if (typeof msg.value !== "string" || !msg.value) return fail("invalid_params", "there is nothing to type");
    const before = wrongTarget(el, msg.field, allow);
    if (before) return fail(before[0], before[1]);
    el.scrollIntoView?.({ block: "center", inline: "center" });
    el.focus?.();
    // Focus runs the page's code, which may have changed the field or its form.
    const after = wrongTarget(el, msg.field, allow);
    if (after) return fail(after[0], after[1]);
    if (!filled.has(el)) {
      filled.add(el);
      filledRefs.push(new WeakRef(el));
    }
    try {
      nativeSet(el, msg.value);
    } catch (_) {
      return fail("step_failed", "the page did not take the text");
    }
    return { ok: true };
  }

  const filledElements = () => filledRefs.map((r) => r.deref()).filter((el) => el && el.isConnected !== false);

  // After a sign-in that stopped part way: take back what was typed.
  function secretClear() {
    for (const el of filledElements()) nativeSet(el, "");
    return { ok: true };
  }

  // What the owner's card calls a control: the page's own words.
  function describe(msg) {
    const el = resolve(msg.ref);
    if (!el) return fail("not_found", `no element ${msg.ref}: look again, the page changed`);
    return { ok: true, role: roleOf(el) || "control", name: nameOf(el) };
  }

  // ---- Finding a sign-in form, for the owner's own "Sign in" button ---------------------------

  const LOGIN_BUTTON = /^\s*(log ?in|sign ?in|continue|next|submit)\s*$/i;
  const LOGIN_PAGE = /log[-_ ]?in|sign[-_ ]?in|auth|session/i;

  const declares = (el, token) =>
    (el.getAttribute?.("autocomplete") || "").toLowerCase().split(/\s+/).includes(token);

  function typeable(el) {
    return !el.disabled && !el.readOnly && visible(el);
  }

  function takesUsername(el) {
    if (el.tagName !== "INPUT" || !USERNAME_TYPES.has((el.type || "text").toLowerCase())) return false;
    return !credentialFieldReason(el);
  }

  // The button that sends the form, or null: the owner presses a doubtful one. One named like a
  // payment or a deletion is never offered.
  function submitFor(field) {
    const all = [...document.querySelectorAll("button, input")];
    const sends = (c) =>
      SUBMIT_TYPES.has((c.getAttribute("type") || (c.tagName === "BUTTON" ? "submit" : "")).toLowerCase());
    const usable = (c) => typeable(c) && !RISKY_NAME.test(nameOf(c));
    const own = field.form ? all.filter((c) => c.form === field.form && sends(c) && usable(c)) : [];
    if (own.length) return own.find((c) => LOGIN_BUTTON.test(nameOf(c))) ?? own[0];
    const named = all.filter((c) => usable(c) && LOGIN_BUTTON.test(nameOf(c)) && c.form === field.form);
    return named.length === 1 ? named[0] : null;
  }

  // Which boxes of this frame take a saved login, as refs. Read from what the page declares, and
  // nothing the page wrote goes back. `secret_fill` checks each box again before it types.
  function loginForm(msg) {
    const allow = Array.isArray(msg.allow) ? msg.allow : [];
    if (!allow.includes(location.origin) || isHqApp()) return { ok: true };
    const inputs = [...document.querySelectorAll("input")].filter(typeable);
    const passwords = inputs.filter(isPassword);
    // Two passwords, or a new one, is a sign-up or a password change.
    if (passwords.length > 1 || passwords.some((el) => declares(el, "new-password"))) {
      return { ok: true, problem: "not_a_sign_in" };
    }
    const password = passwords[0] ?? null;
    let username = null;
    if (password) {
      const before = inputs
        .slice(0, inputs.indexOf(password))
        .filter((el) => takesUsername(el) && el.form === password.form);
      username = before.find((el) => declares(el, "username") || declares(el, "email")) ?? before.at(-1) ?? null;
    } else {
      // A first step that asks only for the account name. A lone email box can as well be a
      // newsletter, so it must say it is for signing in.
      const fields = inputs.filter(takesUsername);
      const said = fields.filter((el) => declares(el, "username"));
      const onLoginPage = LOGIN_PAGE.test(location.pathname)
        ? fields.filter((el) => (el.type || "").toLowerCase() === "email" || declares(el, "email"))
        : [];
      const found = said.length ? said : onLoginPage;
      username = found.length === 1 ? found[0] : null;
    }
    const field = password ?? username;
    if (!field) return { ok: true };
    const submit = submitFor(field);
    const ref = (el) => (el ? refOf(el, "").slice(1, -1) : undefined);
    return { ok: true, username: ref(username), password: ref(password), submit: ref(submit) };
  }

  function liveText() {
    return [...document.querySelectorAll(LIVE_SELECTOR)]
      .filter(visible)
      .map((e) => clip(e.textContent || "", ACT_LIVE_CHARS))
      .filter(Boolean);
  }

  let actBefore = null;
  function actBegin() {
    const root = document.body || document.documentElement;
    actBefore = { lines: collect(root, "", ACT_BUDGET, "").lines, live: liveText(), url: location.href };
    return { ok: true };
  }

  function actEnd() {
    const before = actBefore;
    actBefore = null;
    if (!before) return fail("no_baseline", "act_begin was not called");
    const root = document.body || document.documentElement;
    const now = collect(root, "", ACT_BUDGET, "").lines;
    const { added, removed } = diff(before.lines, now);
    const live = diff(before.live, liveText()).added;
    return {
      ok: true,
      url: location.href,
      added: added.slice(0, ACT_MAX_DIFF),
      removed: removed.slice(0, ACT_MAX_DIFF),
      dialogs: live.slice(0, ACT_MAX_LIVE),
      more: Math.max(added.length - ACT_MAX_DIFF, 0) + Math.max(removed.length - ACT_MAX_DIFF, 0),
    };
  }

  function resourceErrors() {
    const entries = performance.getEntriesByType ? performance.getEntriesByType("resource") : [];
    return {
      ok: true,
      errors: entries
        .filter((e) => e.responseStatus >= 400)
        .slice(-ACT_MAX_DIFF)
        .map((e) => ({ url: String(e.name).split(/[?#]/)[0], status: e.responseStatus, type: e.initiatorType })),
    };
  }

  // A screenshot must not show a secret, whether the field is still type=password or a page
  // switched it to plain text to "reveal" it. The mask is a style on the control, undone after.
  const MASK_ATTR = "data-hq-masked";
  function secretFields() {
    const found = [...document.querySelectorAll("input, textarea")].filter(
      (el) => isPassword(el) || credentialFieldReason(el) || literalRefusal(el),
    );
    // A filled field is masked wherever it is, whatever its type has become since.
    return [...new Set([...found, ...filledElements()])];
  }
  function maskSecrets() {
    for (const el of secretFields()) {
      if (el.hasAttribute(MASK_ATTR)) continue;
      el.setAttribute(MASK_ATTR, el.getAttribute("style") ?? "");
      el.style.setProperty("color", "transparent", "important");
      el.style.setProperty("text-shadow", "none", "important");
      el.style.setProperty("-webkit-text-security", "disc", "important");
    }
    return { ok: true };
  }
  function unmaskSecrets() {
    for (const el of document.querySelectorAll(`[${MASK_ATTR}]`)) {
      const prior = el.getAttribute(MASK_ATTR);
      el.removeAttribute(MASK_ATTR);
      if (prior) el.setAttribute("style", prior);
      else el.removeAttribute("style");
    }
    return { ok: true };
  }

  // A trusted keystroke or insertion goes to whatever has focus, so the page confirms that the
  // approved control is the one that does, and applies the approval rule to it once more.
  function confirmFocus(msg) {
    const el = resolve(msg.ref);
    if (!el) return fail("not_found", `no element ${msg.ref}: look again, the page changed`);
    if (document.activeElement !== el) return fail("focus_mismatch", "the focused control is not the one that was approved");
    if (isHqApp()) return fail("hq_own_page", HQ_APP_REFUSAL);
    if (msg.typing === true && literalRefusal(el)) return fail("literal_refused", literalRefusal(el));
    const risk = sensitiveReason(el);
    if (risk && msg.sensitive !== true) return fail("approval_required", `${risk} needs the owner's approval`);
    return { ok: true };
  }

  // The origin of the document this frame holds right now, so the extension can compare it with
  // the origin the owner approved before it dispatches a step.
  function documentOrigin() {
    return { ok: true, origin: location.origin, ...(isHqApp() ? { hq_app: true } : {}) };
  }

  // Whether the words are on the page as a reader sees it, for `wait`.
  function hasText(msg) {
    const needle = String(msg.text ?? "").toLowerCase();
    const root = document.body || document.documentElement;
    return { ok: true, found: needle !== "" && String(root?.innerText ?? "").toLowerCase().includes(needle) };
  }

  const ACT_HANDLERS = {
    has_text: hasText,
    origin: documentOrigin,
    confirm_focus: confirmFocus,
    shot_mask: maskSecrets,
    shot_unmask: unmaskSecrets,
    act,
    locate,
    iframe_rect: iframeRect,
    hold_upload: holdUpload,
    drop_upload: dropUpload,
    secret_fill: secretFill,
    secret_clear: secretClear,
    describe,
    login_form: loginForm,
    act_begin: actBegin,
    act_end: actEnd,
    resource_errors: resourceErrors,
  };

  // What `watch.js` saw in the page's own world, passed on as it happens: a step that loads the
  // page again would otherwise take it along.
  document.addEventListener?.("hq-page-event", (e) => {
    try {
      chrome.runtime.sendMessage({ hq_page_event: String(e.detail).slice(0, 2000) })?.catch?.(() => {});
    } catch (_) {
      // The extension was reloaded under this page.
    }
  });

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.hq === "hello") {
      sendResponse({ ok: true });
    } else if (msg?.hq === "look") {
      sendResponse(look(msg));
    } else if (msg?.hq === "changes") {
      sendResponse(changes(msg));
    } else if (Object.hasOwn(ACT_HANDLERS, msg?.hq)) {
      try {
        sendResponse(ACT_HANDLERS[msg.hq](msg));
      } catch (err) {
        sendResponse(fail("step_failed", String(err?.message ?? err)));
      }
    }
    return false;
  });

  globalThis.__hqReader = true;
})();
