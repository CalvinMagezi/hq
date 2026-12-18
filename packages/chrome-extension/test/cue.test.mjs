// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const source = fs.readFileSync(new URL("../cue.js", import.meta.url), "utf8");

function node(tag) {
  return {
    tag,
    children: [],
    removed: false,
    append(...kids) { this.children.push(...kids); },
    appendChild(kid) { this.children.push(kid); return kid; },
    attachShadow(init) { this.shadowMode = init.mode; return node("#shadow"); },
    remove() { this.removed = true; },
  };
}

function page({ top = true } = {}) {
  const timers = [];
  let handler;
  const root = node("html");
  const win = {};
  win.top = top ? win : {};
  const context = {
    window: win,
    document: { createElement: node, documentElement: root, body: node("body") },
    chrome: { runtime: { onMessage: { addListener: (fn) => (handler = fn) } } },
    setTimeout: (fn, ms) => { timers.push({ fn, ms }); return timers.length; },
    clearTimeout: (id) => { if (timers[id - 1]) timers[id - 1].fn = null; },
  };
  vm.runInNewContext(source, context);
  return { root, timers, send: (msg) => handler?.(msg) };
}

test("a read shows one cue in a closed shadow root and it goes away", () => {
  const { root, timers, send } = page();
  send({ hq: "look" });
  send({ hq: "changes" });
  assert.equal(root.children.length, 1, "a second read reuses the cue");
  assert.equal(root.children[0].tag, "agent-hq-cue");
  assert.equal(root.children[0].shadowMode, "closed");
  const live = timers.filter((t) => t.fn);
  assert.equal(live.length, 1, "the earlier timer is replaced");
  live[0].fn();
  assert.equal(root.children[0].removed, true);
});

test("other messages and other frames show nothing", () => {
  const top = page();
  top.send({ hq: "hello" });
  assert.equal(top.root.children.length, 0);
  const frame = page({ top: false });
  frame.send({ hq: "look" });
  assert.equal(frame.root.children.length, 0);
});
