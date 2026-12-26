// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import { boot, settle } from "./harness.mjs";

const read = (name) => fs.readFileSync(new URL(`../${name}`, import.meta.url), "utf8");

// The page functions alone, as Chrome would run them: in a world with only a window.
function page(policy) {
  const said = [];
  const listeners = {};
  const native = { alert: () => {}, confirm: () => true, prompt: () => "typed", error: () => {} };
  const window = {
    ...native,
    addEventListener: (name, fn) => (listeners[name] = fn),
    removeEventListener: (name) => delete listeners[name],
  };
  const context = {
    window,
    console: { error: native.error },
    document: { dispatchEvent: (e) => said.push(JSON.parse(e.detail)) },
    CustomEvent: class {
      constructor(_type, init) {
        this.detail = init.detail;
      }
    },
    performance: { now: () => 100, getEntriesByType: () => [] },
    location: { origin: "https://example.com" },
    setTimeout,
    clearTimeout,
    chrome: {},
    Symbol,
  };
  vm.createContext(context);
  vm.runInContext(read("watch.js").split("// What watched pages reported")[0], context);
  const risky = vm.runInContext("RISKY_ANSWER", context);
  context.policy = { accept: false, sensitive: false, text: null, risky, maxMs: 5000, ...policy };
  vm.runInContext("hqPageWatch(policy)", context);
  const end = (ms = 0) => vm.runInContext(`hqPageWatchEnd(${ms})`, context);
  return { window, context, said, listeners, native, end };
}

test("a box is answered Cancel unless the step said accept", async () => {
  const p = page();
  assert.equal(p.window.confirm("Send it?"), false);
  assert.equal(p.window.prompt("Name?", "x"), null);
  p.window.alert("Saved");
  assert.deepEqual(p.said.map((s) => [s.type, s.accepted]), [["confirm", false], ["prompt", false], ["alert", undefined]]);
  const yes = page({ accept: true, text: "august" });
  assert.equal(yes.window.confirm("Send it?"), true);
  assert.equal(yes.window.prompt("Name?", "x"), "august");
});

test("paying or deleting is never said yes to unless the owner approved the step", () => {
  const p = page({ accept: true });
  assert.equal(p.window.confirm("Delete your account?"), false);
  assert.equal(p.said[0].held, true);
  assert.equal(page({ accept: true, sensitive: true }).window.confirm("Delete your account?"), true);
});

test("the page gets its own boxes back after the linger", async () => {
  const p = page();
  p.end(1);
  await settle(20);
  assert.equal(p.window.confirm, p.native.confirm);
  assert.equal(p.listeners.error, undefined);
});

test("errors are passed on", () => {
  const p = page();
  p.context.console.error("save failed", new Error("boom"));
  p.listeners.error({ message: "x is not defined" });
  assert.deepEqual(p.said.map((s) => s.text), ["save failed boom", "x is not defined"]);
});

test("the words held for approval are the ones content.js holds", () => {
  const inContent = read("content.js").match(/const RISKY_NAME =\s*\/(.*)\/i;/)[1];
  const inWatch = read("watch.js").match(/const RISKY_ANSWER =\s*"(.*)";/)[1];
  assert.equal(JSON.parse(`"${inWatch}"`), inContent);
});

const CLICK = { op: "act", tab_id: 7, step: { kind: "click", ref: "e1" } };
const quiet = (req) => (req.hq === "act_end" ? { ok: true, added: [], removed: [], dialogs: [] } : { ok: true });

function downloadsFake(items) {
  let created;
  return {
    api: {
      onCreated: { addListener: (fn) => (created = fn) },
      search: async ({ id }) => items.filter((i) => i.id === id),
    },
    start: (item) => created(item),
  };
}

test("an act reports the boxes, errors and downloads it set off, and nothing when there are none", async () => {
  const item = {
    id: 3, referrer: "https://example.com/a", url: "https://files.example.net/s.csv",
    filename: "/downloads/s.csv", state: "complete", fileSize: 12,
  };
  const other = { ...item, id: 4, referrer: "https://elsewhere.example.org/", url: "https://elsewhere.example.org/x" };
  const downloads = downloadsFake([item, other]);
  let onClick = () => {};
  const t = boot({
    downloads: downloads.api,
    onFrame: (req) => {
      if (req.hq === "act") onClick();
      return quiet(req);
    },
  });
  const act = async () => (await t.run(CLICK, 2000)).result;

  const plain = await act();
  assert.deepEqual([plain.diff.pop_ups, plain.diff.page_errors, plain.diff.downloads], [undefined, undefined, undefined]);

  onClick = () => {
    downloads.start(item);
    downloads.start(other);
    const say = (e) => t.listeners.popup({ hq_page_event: JSON.stringify(e) }, { id: "ext", tab: { id: 7 }, url: "https://example.com/a" }, () => {});
    say({ kind: "dialog", type: "confirm", message: "Send it?", accepted: false });
    say({ kind: "error", text: `token=${"abcdef0123456789".repeat(2)}` }); // made up, built here
  };
  const busy = await act();
  assert.equal(busy.diff.pop_ups[0].answered, "cancel");
  assert.equal(busy.diff.page_errors[0], "[redacted]");
  assert.deepEqual(busy.diff.downloads, [{ name: "s.csv", path: item.filename, state: "complete", bytes: 12 }]);
});
