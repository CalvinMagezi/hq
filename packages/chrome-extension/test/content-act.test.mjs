// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const source = fs.readFileSync(new URL("../content.js", import.meta.url), "utf8");

function el(tag, attrs = {}, text = "") {
  const node = {
    nodeType: 1,
    tagName: tag.toUpperCase(),
    childNodes: text ? [{ nodeType: 3, textContent: text }] : [],
    hidden: false,
    shadowRoot: null,
    isContentEditable: false,
    parentElement: null,
    isConnected: true,
    clicks: 0,
    events: [],
    rect: { left: 0, top: 0, width: 40, height: 20 },
    type: attrs.type,
    getAttribute: (k) => attrs[k] ?? null,
    hasAttribute: (k) => k in attrs,
    getBoundingClientRect() {
      return this.rect;
    },
    click() {
      this.clicks += 1;
    },
    focus() {},
    scrollIntoView() {},
    contains: (other) => other === node,
    dispatchEvent(e) {
      this.events.push(e.type);
    },
    get textContent() {
      return text;
    },
  };
  return node;
}

class Ev {
  constructor(type, init) {
    this.type = type;
    Object.assign(this, init);
  }
}
class FakeInput {
  set value(v) {
    this._v = v;
  }
  get value() {
    return this._v;
  }
}

function page(children) {
  const body = { nodeType: 1, tagName: "BODY", childNodes: children, getAttribute: () => null, hasAttribute: () => false, shadowRoot: null };
  children.forEach((c) => (c.parentElement = body));
  let handler;
  const document = {
    body,
    documentElement: null,
    title: "T",
    activeElement: null,
    forms: [],
    getElementById: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    elementFromPoint: () => document.top ?? null,
  };
  const context = {
    Node: { TEXT_NODE: 3, ELEMENT_NODE: 1 },
    chrome: { runtime: { onMessage: { addListener: (fn) => (handler = fn) } } },
    getComputedStyle: () => ({ display: "block", visibility: "visible" }),
    document,
    window: {},
    Event: Ev,
    MouseEvent: Ev,
    KeyboardEvent: Ev,
    HTMLInputElement: FakeInput,
    HTMLTextAreaElement: FakeInput,
    WeakRef,
    location: { href: "https://example.com/", origin: "https://example.com" },
    globalThis: {},
  };
  vm.runInNewContext(source, context);
  const ask = (hq, msg = {}) => {
    let out;
    handler({ hq, ...msg }, null, (r) => (out = JSON.parse(JSON.stringify(r))));
    return out;
  };
  return { ask, document };
}

test("a password field is never driven without the owner's approval, and its value is never read", () => {
  const pw = el("input", { type: "password" });
  const { ask } = page([pw]);
  assert.match(ask("look").lines.join("\n"), /password, value withheld/);
  const refused = ask("act", { step: { kind: "fill", ref: "e1", text: "hunter2" } });
  assert.equal(refused.code, "approval_required");
  assert.equal(pw._v, undefined);
  assert.equal(ask("act", { step: { kind: "fill", ref: "e1", text: "hunter2", sensitive: true } }).ok, true);
  assert.equal(pw._v, "hunter2");
  assert.ok(!JSON.stringify(ask("look")).includes("hunter2"));
});

test("a control named like a payment or a deletion needs approval, a plain one does not", () => {
  const pay = el("button", {}, "Pay now");
  const save = el("button", {}, "Save draft");
  const { ask } = page([pay, save]);
  ask("look");
  assert.equal(ask("act", { step: { kind: "click", ref: "e1" } }).code, "approval_required");
  assert.equal(pay.clicks, 0);
  assert.equal(ask("act", { step: { kind: "click", ref: "e2" } }).ok, true);
  assert.equal(save.clicks, 1);
  assert.equal(ask("act", { step: { kind: "click", ref: "e1", sensitive: true } }).ok, true);
  assert.equal(pay.clicks, 1);
});

test("Enter in a field whose form submits through a risky button needs approval", () => {
  const pay = el("button", { type: "submit" }, "Pay now");
  const cancel = el("button", { type: "button" }, "Delete draft");
  const safe = el("button", { type: "submit" }, "Save");
  const form = (...controls) => ({ querySelectorAll: () => controls });
  const risky = el("input", { type: "text" });
  risky.form = form(cancel, pay);
  const plain = el("input", { type: "text" });
  plain.form = form(cancel, safe);
  const { ask, document } = page([risky, plain]);
  ask("look");

  document.activeElement = risky;
  const refused = ask("act", { step: { kind: "press", ref: "e1", key: "Enter" } });
  assert.equal(refused.code, "approval_required");
  assert.match(refused.message, /Pay now/);
  assert.ok(!risky.events.includes("keydown"), "the keystroke never reached the page");
  assert.equal(ask("act", { step: { kind: "press", key: "Enter" } }).code, "approval_required");
  assert.equal(ask("act", { step: { kind: "press", ref: "e1", key: "Enter", sensitive: true } }).ok, true);
  assert.ok(risky.events.includes("keydown"));

  assert.equal(ask("act", { step: { kind: "press", ref: "e2", key: "Enter" } }).ok, true);
  assert.equal(ask("act", { step: { kind: "press", ref: "e1", key: "a" } }).ok, true);
});

test("a covered control asks for the trusted path instead of a fake click", () => {
  const btn = el("button", {}, "Next");
  const { ask, document } = page([btn]);
  ask("look");
  document.top = el("div");
  const res = ask("act", { step: { kind: "click", ref: "e1" } });
  assert.equal(res.code, "not_actionable");
  assert.equal(res.retry_trusted, true);
  assert.equal(btn.clicks, 0);
});

test("an unknown or stale ref says to look again", () => {
  const { ask } = page([el("button", {}, "Next")]);
  assert.equal(ask("act", { step: { kind: "click", ref: "e9" } }).code, "not_found");
});

test("act_begin and act_end report what appeared and went", () => {
  const body = [el("button", {}, "Open")];
  const { ask } = page(body);
  ask("act_begin");
  body.push(el("button", {}, "Done"));
  const after = ask("act_end");
  assert.deepEqual(after.added, ['[e2] button "Done"']);
  assert.equal(ask("act_end").code, "no_baseline");
});

test("a card or credential field typed as plain text needs approval, even without type=password", () => {
  const card = el("input", { type: "text", autocomplete: "cc-number" });
  const named = el("input", { type: "text" });
  named.name = "cvv";
  const plain = el("input", { type: "text" });
  plain.name = "nickname";
  const { ask } = page([card, named, plain]);
  ask("look");
  assert.equal(ask("act", { step: { kind: "fill", ref: "e1", text: "4111" } }).code, "approval_required");
  assert.equal(ask("act", { step: { kind: "fill", ref: "e2", text: "123" } }).code, "approval_required");
  assert.equal(card._v, undefined);
  assert.equal(named._v, undefined);
  assert.equal(ask("act", { step: { kind: "fill", ref: "e3", text: "me" } }).ok, true);
});

test("a field that becomes a password when focused is refused before anything is written", () => {
  const sly = el("input", { type: "text" });
  sly.focus = () => {
    sly.type = "password";
  };
  const { ask } = page([sly]);
  ask("look");
  const out = ask("act", { step: { kind: "fill", ref: "e1", text: "hunter2" } });
  assert.equal(out.code, "approval_required");
  assert.equal(sly._v, undefined);
});

test("a card field named only by its label needs approval, however the label is attached", () => {
  const byFor = el("input", { type: "text" });
  byFor.labels = [{ textContent: "Card number" }];
  const wrapped = el("input", { type: "text" });
  wrapped.closest = (sel) => (sel === "label" ? { textContent: "Security code (CVV)" } : null);
  const described = el("input", { type: "text", "aria-labelledby": "lbl" });
  const plain = el("input", { type: "text" });
  plain.labels = [{ textContent: "Nickname" }];
  const { ask, document } = page([byFor, wrapped, described, plain]);
  document.getElementById = (id) => (id === "lbl" ? { textContent: "Expiry and card number" } : null);
  ask("look");
  for (const ref of ["e1", "e2", "e3"]) {
    assert.equal(ask("act", { step: { kind: "fill", ref, text: "4111" } }).code, "approval_required", ref);
  }
  assert.equal(ask("act", { step: { kind: "fill", ref: "e4", text: "me" } }).ok, true);
  assert.equal(ask("locate", { ref: "e1" }).sensitive, "card or credential field");
});

test("the frame reports the origin of the document it holds", () => {
  const { ask } = page([]);
  assert.deepEqual(ask("origin"), { ok: true, origin: "https://example.com" });
});
