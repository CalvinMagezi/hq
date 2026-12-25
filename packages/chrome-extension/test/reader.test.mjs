// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const source = fs.readFileSync(new URL("../content.js", import.meta.url), "utf8");

function el(tag, children = [], attrs = {}) {
  const node = {
    nodeType: 1,
    tagName: tag.toUpperCase(),
    childNodes: children,
    hidden: false,
    shadowRoot: null,
    isContentEditable: false,
    parentElement: null,
    getAttribute: (k) => attrs[k] ?? null,
    hasAttribute: (k) => k in attrs,
    get textContent() {
      return this.childNodes.map((c) => c.textContent).join(" ");
    },
  };
  children.forEach((c) => (c.parentElement = node));
  return node;
}
const text = (t) => ({ nodeType: 3, textContent: t });

// A page whose reader is a fresh content script; `page.body` and `page.url` can change between reads.
function reader(body, url = "https://example.com/a") {
  const page = { body, url };
  let handler;
  const context = {
    Node: { TEXT_NODE: 3, ELEMENT_NODE: 1 },
    chrome: { runtime: { onMessage: { addListener: (fn) => (handler = fn) } } },
    getComputedStyle: () => ({ display: "block", visibility: "visible" }),
    document: {
      get body() {
        return page.body;
      },
      documentElement: null,
      title: "T",
      activeElement: null,
      forms: [],
      getElementById: () => null,
      querySelector: () => null,
      querySelectorAll: () => [],
    },
    get location() {
      return { href: page.url };
    },
    globalThis: {},
  };
  vm.runInNewContext(source, context);
  const ask = (hq, msg = {}) => {
    let out;
    handler({ hq, ...msg }, null, (r) => (out = JSON.parse(JSON.stringify(r))));
    return out;
  };
  return { page, look: (m) => ask("look", m), changes: (m) => ask("changes", m) };
}

const para = (t) => el("p", [text(t)]);
const long = (n) => Array.from({ length: n }, (_, i) => para(`filler line number ${i} `.repeat(4)));

test("query is applied before the char cap", () => {
  const body = el("body", [...long(400), para("needle at the very end")]);
  const r = reader(body);
  const capped = r.look({ max_chars: 500 });
  assert.equal(capped.truncated, true);
  assert.equal(capped.lines.some((l) => l.includes("needle")), false);
  const hit = r.look({ max_chars: 500, query: "needle" });
  assert.deepEqual(hit.lines, ['text "needle at the very end"']);
  assert.equal(hit.truncated, false);
});

test("changes reports the delta since the previous look", () => {
  const body = el("body", [para("one"), para("two")]);
  const r = reader(body);
  r.look({});
  r.page.body = el("body", [para("two"), para("three")]);
  const c = r.changes({});
  assert.equal(c.first, false);
  assert.deepEqual(c.added, ['text "three"']);
  assert.deepEqual(c.removed, ['text "one"']);
  // The changes call is itself the next baseline.
  assert.deepEqual(r.changes({}).added, []);
});

test("changes without a baseline, or after a different scope, query or address, starts over", () => {
  const body = el("body", [para("one"), para("two")]);
  const r = reader(body);
  const first = r.changes({});
  assert.equal(first.first, true);
  assert.equal(first.lines.length, 2);

  r.look({ query: "one" });
  r.page.body = el("body", [para("one"), para("two"), para("one more")]);
  const sameQuery = r.changes({ query: "one" });
  assert.equal(sameQuery.first, false);
  assert.deepEqual(sameQuery.added, ['text "one more"']);

  assert.equal(r.changes({ query: "two" }).first, true);
  assert.equal(r.changes({ scope: "main", query: "two" }).first, true);

  r.page.url = "https://example.com/b";
  assert.equal(r.changes({ scope: "main", query: "two" }).first, true);
});

test("query filters the delta, not only the first read", () => {
  const r = reader(el("body", [para("alpha")]));
  r.look({ query: "beta" });
  r.page.body = el("body", [para("alpha"), para("beta"), para("gamma")]);
  assert.deepEqual(r.changes({ query: "beta" }).added, ['text "beta"']);
});

test("a card, a code or a shown password is never read back, and other fields still are", () => {
  const field = (attrs, value) => {
    const made = el("input", [], { type: "text", ...attrs });
    made.type = "text";
    made.value = value;
    for (const key of ["name", "id", "placeholder"]) made[key] = attrs[key] ?? "";
    return made;
  };
  const { look } = reader(el("body", [
    field({ autocomplete: "cc-number", "aria-label": "Number" }, "4111 1111"),
    field({ autocomplete: "one-time-code", "aria-label": "From the message" }, "482913"),
    field({ autocomplete: "current-password", "aria-label": "Secret word" }, "shown-canary"),
    field({ name: "cvv", "aria-label": "Three digits" }, "737"),
    field({ name: "city", "aria-label": "City" }, "Kampala"),
  ]));
  const read = look().lines.join("\n");
  for (const secret of ["4111", "482913", "shown-canary", "737"]) assert.ok(!read.includes(secret), read);
  assert.equal(read.match(/value withheld/g).length, 4);
  assert.match(read, /City" \(value="Kampala"\)/);
});
