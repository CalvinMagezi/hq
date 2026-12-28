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

function page(children, at = {}, extra = {}) {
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
    location: { href: "https://example.com/login", origin: "https://example.com", ...at },
    URL,
    globalThis: {},
    ...extra,
  };
  vm.runInNewContext(source, context);
  const ask = (hq, msg = {}) => {
    let out;
    handler({ hq, ...msg }, null, (r) => (out = JSON.parse(JSON.stringify(r))));
    return out;
  };
  return { ask, document, context };
}

test("a password is never typed as text, approved or not, and its value is never read", () => {
  const pw = el("input", { type: "password" });
  const { ask } = page([pw]);
  assert.match(ask("look").lines.join("\n"), /password, value withheld/);
  for (const sensitive of [false, true]) {
    for (const step of [{ kind: "fill", text: "hunter2" }, { kind: "press", key: "h" }]) {
      const refused = ask("act", { step: { ...step, ref: "e1", sensitive } });
      assert.equal(refused.code, "literal_refused");
      assert.match(refused.message, /fill_secret/);
    }
  }
  assert.equal(ask("confirm_focus", { ref: "e1", sensitive: true, typing: true }).code, "focus_mismatch");
  assert.equal(pw._v, undefined);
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

test("a field that holds some other secret still only needs the owner's card", () => {
  const token = el("input", { type: "text" });
  token.name = "api_key";
  const { ask } = page([token]);
  ask("look");
  assert.equal(ask("act", { step: { kind: "fill", ref: "e1", text: "k" } }).code, "approval_required");
  assert.equal(ask("act", { step: { kind: "fill", ref: "e1", text: "k", sensitive: true } }).ok, true);
});

test("card and code fields are typed by the owner, whatever type the page gives them", () => {
  const card = el("input", { type: "text", autocomplete: "cc-number" });
  const named = el("input", { type: "text" });
  named.name = "cvv";
  const plain = el("input", { type: "text" });
  plain.name = "nickname";
  const { ask } = page([card, named, plain]);
  ask("look");
  for (const ref of ["e1", "e2"]) {
    const out = ask("act", { step: { kind: "fill", ref, text: "4111", sensitive: true } });
    assert.equal(out.code, "literal_refused");
    assert.match(out.message, /owner types it/);
  }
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
  assert.equal(out.code, "literal_refused");
  assert.equal(sly._v, undefined);
});

test("a card field named only by its label is the owner's to type, however the label is attached", () => {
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
    assert.equal(ask("act", { step: { kind: "fill", ref, text: "4111" } }).code, "literal_refused", ref);
  }
  assert.equal(ask("act", { step: { kind: "fill", ref: "e4", text: "me" } }).ok, true);
  assert.equal(ask("locate", { ref: "e1" }).sensitive, "card or credential field");
});

test("the frame reports the origin of the document it holds", () => {
  const { ask } = page([]);
  assert.deepEqual(ask("origin"), { ok: true, origin: "https://example.com" });
});

test("locate says when something covers the control, and a label over its own input is fine", () => {
  const btn = el("button", {}, "Go");
  const overlay = el("div", {});
  const input = el("input", { type: "checkbox" });
  const label = el("label", {});
  label.control = input;
  const under = el("span", {});
  under.closest = (sel) => (sel === "label" ? label : null);
  const { ask, document } = page([btn, input]);
  ask("look");
  assert.equal(ask("locate", { ref: "e1" }).covered, false, "nothing on top");
  document.top = btn;
  assert.equal(ask("locate", { ref: "e1" }).covered, false, "the control itself");
  document.top = overlay;
  assert.equal(ask("locate", { ref: "e1" }).covered, true, "an overlay");
  document.top = under;
  assert.equal(ask("locate", { ref: "e2" }).covered, false, "its own label");
  btn.rect = { left: 0, top: 0, width: 0, height: 0 };
  document.top = null;
  assert.equal(ask("locate", { ref: "e1" }).covered, true, "collapsed");
});

test("a control inside an open shadow tree is looked up in its own root, not reported as its host", () => {
  const btn = el("button", {}, "Go");
  const host = el("div", {});
  const { ask, document } = page([btn]);
  ask("look");
  btn.getRootNode = () => ({ elementFromPoint: () => btn });
  document.top = host;
  assert.equal(ask("locate", { ref: "e1" }).covered, false, "the shadow root says the button is on top");
  btn.getRootNode = () => ({ elementFromPoint: () => host });
  assert.equal(ask("locate", { ref: "e1" }).covered, true, "something else is on top inside the root");
});

test("a frame is found by its address only when exactly one has it, and says if it is covered", () => {
  const { ask, document } = page([]);
  const frame = (src, left) => ({ src, clientLeft: 0, clientTop: 0, getBoundingClientRect: () => ({ left, top: 30, width: 200, height: 100 }) });
  const a = frame("https://pay.example.net/f", 100);
  document.querySelectorAll = () => [a, frame("https://pay.example.net/f", 400)];
  const two = ask("iframe_rect", { url: "https://pay.example.net/f" });
  assert.equal(two.code, "ambiguous_frame");
  document.querySelectorAll = () => [a];
  assert.deepEqual(ask("iframe_rect", { url: "https://other.example/" }).code, "not_found");
  assert.deepEqual(ask("iframe_rect", { url: "https://pay.example.net/f" }), { ok: true, x: 100, y: 30, covered: false });
  document.top = a;
  assert.equal(ask("iframe_rect", { url: "https://pay.example.net/f", px: 5, py: 6 }).covered, false);
  document.top = el("div", {});
  assert.equal(ask("iframe_rect", { url: "https://pay.example.net/f", px: 5, py: 6 }).covered, true);
});

test("an upload input is held in the reader's own world, never marked on the page", () => {
  const input = el("input", { type: "file" });
  input.type = "file";
  input.setAttribute = () => assert.fail("nothing is written on the page");
  const { ask, context } = page([input, el("input", { type: "text" })]);
  ask("look");
  assert.equal(ask("hold_upload", { ref: "e2", token: "t0" }).code, "not_file_input");
  assert.equal(ask("hold_upload", { ref: "e1", token: "t1" }).ok, true);
  assert.equal(context.globalThis.__hqUpload("t1"), input);
  assert.equal(context.globalThis.__hqUpload("t2"), null);
  input.isConnected = false;
  assert.equal(context.globalThis.__hqUpload("t1"), null);
  input.isConnected = true;
  ask("drop_upload", { token: "t1" });
  assert.equal(context.globalThis.__hqUpload("t1"), null);
});

// ---- Saved logins ------------------------------------------------------------------------------

const SITE = ["https://example.com"];
const CANARY = "canary-9f2Kd";

function loginPage({ action = null, formaction = null, at } = {}) {
  const form = el("form", action === null ? {} : { action });
  const user = el("input", { type: "email", "aria-label": "Email" });
  const pass = el("input", { type: "password", "aria-label": "Password" });
  const go = el("button", formaction === null ? {} : { formaction }, "Sign in");
  go.type = "submit";
  for (const c of [user, pass, go]) c.form = form;
  const built = page([user, pass, go], at);
  built.document.querySelectorAll = (sel) =>
    sel === "button, input" ? [user, pass, go] : sel === "input, textarea" ? [user, pass] : [];
  built.ask("look");
  const fill = (ref, field, more = {}) => built.ask("secret_fill", { ref, field, value: CANARY, allow: SITE, ...more });
  return { ...built, form, user, pass, fill };
}

test("a saved login is typed into the matching fields and never read back", () => {
  const { ask, user, pass, fill } = loginPage({ action: "/session" });
  assert.equal(fill("e1", "username").ok, true);
  assert.equal(fill("e2", "password").ok, true);
  assert.equal(user._v, CANARY);
  assert.equal(pass._v, CANARY);
  assert.deepEqual(pass.events, ["input", "change"]);
  // The page reveals both as plain text: still withheld, still masked.
  user.value = CANARY;
  pass.value = CANARY;
  pass.type = "text";
  const read = ask("look").lines.join("\n");
  assert.ok(!read.includes(CANARY), read);
  assert.equal(read.match(/filled from a saved login/g).length, 2);
  const masked = [];
  for (const c of [user, pass]) {
    c.setAttribute = () => masked.push(c);
    c.style = { setProperty() {} };
  }
  ask("shot_mask");
  assert.equal(masked.length, 2);
  ask("secret_clear");
  assert.equal(user._v, "");
  assert.equal(pass._v, "");
});

test("a saved login is not typed on another site, into another kind of field, or a form that posts away", () => {
  const cases = [
    [{ at: { origin: "https://evil.test", href: "https://evil.test/" } }, "e2", "password", "origin_mismatch"],
    [{}, "e1", "password", "wrong_field"],
    [{}, "e2", "username", "wrong_field"],
    [{}, "e3", "password", "wrong_field"],
    [{ action: "https://collect.evil.test/x" }, "e2", "password", "form_leaves_site"],
    [{ formaction: "//collect.evil.test/x" }, "e1", "username", "form_leaves_site"],
    [{ action: "http://example.com/x" }, "e2", "password", "form_leaves_site"],
  ];
  for (const [setup, ref, field, code] of cases) {
    const { user, pass, fill } = loginPage(setup);
    const out = fill(ref, field);
    assert.equal(out.code, code, JSON.stringify([setup, ref, field, out]));
    assert.ok(!JSON.stringify(out).includes(CANARY));
    assert.equal(user._v, undefined);
    assert.equal(pass._v, undefined);
  }
  // Nowhere to send, and the page's own address, are both fine.
  for (const action of [null, "", "javascript:void(0)"]) {
    assert.equal(loginPage({ action }).fill("e2", "password").ok, true, String(action));
  }
});

test("a field the page changes on focus, locks or hides takes nothing", () => {
  for (const [change, code] of [
    [(pass) => (pass.type = "text"), "wrong_field"],
    [(pass, form) => (form.getAttribute = () => "https://evil.test/"), "form_leaves_site"],
  ]) {
    const { pass, form, fill } = loginPage({ action: "/session" });
    pass.focus = () => change(pass, form);
    assert.equal(fill("e2", "password").code, code);
    assert.equal(pass._v, undefined);
  }
  for (const flag of ["disabled", "readOnly", "hidden"]) {
    const { pass, fill } = loginPage();
    pass[flag] = true;
    assert.notEqual(fill("e2", "password").ok, true, flag);
    assert.equal(pass._v, undefined);
  }
});

test("describe gives the page's role and name for a control, never its value", () => {
  const { ask, fill } = loginPage();
  fill("e1", "username");
  assert.deepEqual(ask("describe", { ref: "e1" }), { ok: true, role: "textbox", name: "Email" });
  assert.equal(ask("describe", { ref: "e99" }).code, "not_found");
});

test("a covered link is followed by the link itself, a covered button is not", () => {
  const link = el("a", { href: "https://example.com/v" }, "Watch");
  link.href = "https://example.com/v";
  const { ask, document } = page([link]);
  ask("look");
  document.top = el("div");
  const res = ask("act", { step: { kind: "click", ref: "e1" } });
  assert.equal(res.ok, true);
  assert.match(res.note, /link itself/);
  assert.equal(link.clicks, 1);
  const where = ask("locate", { ref: "e1" });
  assert.equal(where.covered, true);
  assert.equal(where.href, "https://example.com/v");
});

test("HQ's own app is read and scrolled, never pressed or typed in", () => {
  const allow = el("button", {}, "Allow");
  const { ask, document } = page([allow]);
  ask("look");
  document.querySelector = (s) => (s === 'meta[name="agent-hq-app"]' ? {} : null);
  for (const sensitive of [false, true]) {
    const res = ask("act", { step: { kind: "click", ref: "e1", sensitive } });
    assert.equal(res.code, "hq_own_page");
  }
  assert.equal(ask("locate", { ref: "e1" }).code, "hq_own_page");
  assert.equal(ask("origin").hq_app, true);
  assert.equal(ask("act", { step: { kind: "scroll", ref: "e1" } }).ok, true);
  assert.equal(allow.clicks, 0);
});

test("a code from the page before this one names nothing on the next", () => {
  const loadedAt = (timeOrigin) => page([el("button", {}, "Save")], {}, { performance: { timeOrigin } });
  const first = loadedAt(1_700_000_000_000);
  const next = loadedAt(1_700_000_004_321);
  const code = /\[(e\d+)\]/.exec(first.ask("look").lines[0])[1];
  next.ask("act_begin");
  assert.equal(next.ask("act", { step: { kind: "click", ref: code } }).code, "not_found");
});

test("check and uncheck read a drawn switch's state, and refuse what has none", () => {
  const on = el("div", { role: "switch", "aria-checked": "true" }, "Wifi");
  const plain = el("button", {}, "Next");
  const { ask } = page([on, plain]);
  ask("look");
  assert.equal(ask("act", { step: { kind: "check", ref: "e1" } }).ok, true);
  assert.equal(on.clicks, 0, "it was already on");
  assert.equal(ask("act", { step: { kind: "uncheck", ref: "e1" } }).ok, true);
  assert.equal(on.clicks, 1);
  assert.equal(ask("act", { step: { kind: "check", ref: "e2" } }).code, "wrong_control");
  assert.equal(plain.clicks, 0);
});

test("a step that would do nothing says why instead of ok", () => {
  const off = el("button", {}, "Send");
  off.disabled = true;
  const fixed = el("input", { type: "text" });
  fixed.readOnly = true;
  const pick = el("select", {}, "");
  pick.options = [
    { value: "ug", textContent: "Uganda" },
    { value: "ke", textContent: "Kenya" },
  ];
  const drawn = el("div", { role: "combobox" }, "Country");
  const { ask } = page([off, fixed, pick, drawn]);
  ask("look");
  const step = (s) => ask("act", { step: s });
  assert.equal(step({ kind: "click", ref: "e1" }).code, "disabled");
  assert.equal(off.clicks, 0);
  assert.equal(ask("locate", { ref: "e1", kind: "click" }).code, "disabled");
  assert.equal(step({ kind: "fill", ref: "e2", text: "x" }).code, "read_only");
  assert.match(step({ kind: "select", ref: "e3", value: "Peru" }).message, /"Uganda", "Kenya"/);
  assert.match(step({ kind: "select", ref: "e4", value: "Peru" }).message, /not a native drop-down/);
});

test("a scroll that moves nothing says so", () => {
  const { ask } = page([el("button", {}, "Next")], {}, { window: { scrollX: 0, scrollY: 0, scrollBy() {} } });
  assert.match(ask("act", { step: { kind: "scroll", dy: 400 } }).note, /nothing moved/);
});

test("a look marks dialogs, states, unnamed controls and link addresses", () => {
  const tab = el("div", { role: "tab", "aria-selected": "true" }, "Files");
  const menu = el("button", { "aria-expanded": "false", "data-testid": "more" }, "");
  const link = el("a", { href: "/x" }, "Docs");
  link.href = "https://example.com/docs";
  link.closest = () => link;
  const dialog = el("div", { role: "dialog", "aria-label": "Share" }, "");
  dialog.childNodes = [el("button", {}, "Done")];
  const { ask } = page([tab, menu, link, dialog]);
  assert.deepEqual(ask("look", { links: true }).lines, [
    '[e1] tab "Files" (selected)',
    '[e2] button "" (collapsed, id="more")',
    '[e3] link "Docs" -> https://example.com/docs',
    'dialog "Share" open',
    '[e4] button "Done"',
    "end of dialog",
  ]);
});

test("a long page is read in parts, and a part does not become the baseline", () => {
  const buttons = Array.from({ length: 5 }, (_, i) => el("button", {}, `B${i}`));
  const { ask } = page(buttons);
  ask("look");
  const rest = ask("look", { from: 3 });
  assert.equal(rest.skipped, 3);
  assert.deepEqual(rest.lines.map((l) => l.split('"')[1]), ["B3", "B4"]);
  assert.equal(ask("changes").first, false);
  assert.deepEqual(ask("changes", { reader: "helper-1" }).first, true, "each reader has its own baseline");
});

// ---- The sign-in boxes, for the "Sign in" button on a Lockbox login -----------------------------

function findForm(nodes, at = {}) {
  const made = page(nodes, at);
  made.document.querySelectorAll = (selector) => {
    const tags = selector.split(",").map((s) => s.trim().toUpperCase());
    return nodes.filter((n) => tags.includes(n.tagName));
  };
  return (allow = ["https://example.com"]) => made.ask("login_form", { allow });
}

const box = (type, attrs = {}, form = null) => Object.assign(el("input", { type, ...attrs }), { form });
const button = (name, attrs = {}, form = null) => Object.assign(el("button", attrs, name), { form });

test("a sign-in form gives the two boxes and the button that sends them, never a value", () => {
  const form = {};
  const search = box("search");
  const email = box("email", {}, form);
  const password = box("password", {}, form);
  const show = button("Show", { type: "button" }, form);
  const send = button("Sign in", {}, form);
  email._v = "someone@example.com";
  const found = findForm([search, email, password, show, send])();
  assert.deepEqual(Object.keys(found).sort(), ["ok", "password", "submit", "username"]);
  assert.ok(!JSON.stringify(found).includes("someone@example.com"));
  assert.equal(new Set([found.username, found.password, found.submit]).size, 3);
});

test("nothing is offered on another site, on a sign-up, or for a newsletter box", () => {
  const form = {};
  const password = box("password", {}, form);
  assert.deepEqual(findForm([password])(["https://other.example.com"]), { ok: true });
  const twice = findForm([password, box("password", {}, form)])();
  assert.equal(twice.problem, "not_a_sign_in");
  assert.equal(findForm([box("password", { autocomplete: "new-password" }, form)])().problem, "not_a_sign_in");
  const newsletter = findForm([box("email")], { pathname: "/", href: "https://example.com/" })();
  assert.deepEqual(newsletter, { ok: true });
});

test("a first step that asks only for the account name is found when it says so", () => {
  const form = {};
  const email = box("email", {}, form);
  const next = button("Next", {}, form);
  const found = findForm([email, next], { pathname: "/login" })();
  assert.ok(found.username && found.submit && !found.password);
  const said = findForm([box("text", { autocomplete: "username" }, form)], { pathname: "/" })();
  assert.ok(said.username);
});

test("a button named like a payment is never pressed for a sign-in", () => {
  const form = {};
  const password = box("password", {}, form);
  const pay = button("Pay now", {}, form);
  const found = findForm([password, pay])();
  assert.ok(found.password);
  assert.equal(found.submit, undefined);
});

test("Enter sends a form only from a one-line field whose page left the key alone", () => {
  const sends = (tag, prevented, key = "Enter") => {
    let sent = 0;
    const field = el(tag, tag === "input" ? { type: "text" } : {});
    field.form = { requestSubmit: () => (sent += 1), querySelectorAll: () => [] };
    field.dispatchEvent = (e) => {
      field.events.push(e.type);
      return !(prevented && e.type === "keydown");
    };
    const { ask } = page([field]);
    ask("look");
    const res = ask("act", { step: { kind: "press", ref: "e1", key } });
    assert.equal(res.ok, true, res.message);
    return sent;
  };
  assert.equal(sends("input", false), 1);
  assert.equal(sends("input", true), 0, "the page sent it itself");
  assert.equal(sends("textarea", false), 0, "a new line, not a send");
  assert.equal(sends("input", false, "Shift+Enter"), 0);
});

test("a key can be held with others, never for the clipboard, and a send shortcut asks", () => {
  const box = el("textarea");
  const seen = [];
  box.dispatchEvent = (e) => {
    if (e.type === "keydown") seen.push([e.key, e.code, e.ctrlKey, e.metaKey, e.shiftKey]);
    return true;
  };
  const { ask } = page([box]);
  ask("look");
  const press = (key, extra = {}) => ask("act", { step: { kind: "press", ref: "e1", key, ...extra } });
  assert.equal(press("Meta+k").ok, true);
  assert.equal(press("Control+Shift+P").ok, true);
  assert.deepEqual(seen, [
    ["k", "KeyK", false, true, false],
    ["P", "KeyP", true, false, true],
  ]);
  for (const key of ["Control+v", "Meta+C", "cmd+x", "Shift+Insert"]) {
    assert.equal(press(key).code, "blocked", key);
  }
  for (const key of ["Control+Enter", "Meta+Enter"]) {
    assert.equal(press(key).code, "approval_required", key);
    assert.equal(press(key, { sensitive: true }).ok, true, key);
  }
  assert.equal(seen.length, 4);
});
