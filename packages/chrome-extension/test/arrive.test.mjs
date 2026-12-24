// Run: node --test packages/chrome-extension/test
// A command that follows `open` or a click on a link reaches the tab before the new page does.
import test from "node:test";
import assert from "node:assert/strict";
import { boot } from "./harness.mjs";

const PAGE = { found: true, url: "https://example.com/b", title: "B", lines: ['[e1] heading1 "B"'], truncated: false };
const reads = (req) => (req.hq === "look" ? PAGE : { ok: true });

test("look waits for a tab that was just opened and has no address yet", async () => {
  const b = boot({ tab: { url: "", pendingUrl: "https://example.com/b", status: "loading" }, onFrame: reads });
  setTimeout(() => Object.assign(b.state.tab, { url: "https://example.com/b", pendingUrl: undefined }), 250);
  const res = await b.run({ op: "look", tab_id: 7 }, 2000);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.match(res.result.text, /heading1 "B"/);
});

test("look after a click waits for the page the tab is on its way to", async () => {
  const b = boot({ tab: { pendingUrl: "https://example.com/b", status: "loading" }, onFrame: reads });
  let arrived = false;
  setTimeout(() => {
    arrived = true;
    Object.assign(b.state.tab, { url: "https://example.com/b", pendingUrl: undefined });
  }, 250);
  await b.run({ op: "look", tab_id: 7 }, 2000);
  assert.equal(arrived, true, "the old page was read");
});

test("a page that never answers is named as still loading, and a settled tab costs no wait", async () => {
  const slow = boot({ tab: { url: "", pendingUrl: "https://example.com/b", status: "loading" } });
  const res = await slow.run({ op: "look", tab_id: 7 }, 7000);
  assert.equal(res.error.code, "still_loading");

  const settled = boot({ onFrame: reads });
  const started = Date.now();
  await settled.run({ op: "look", tab_id: 7 });
  assert.ok(Date.now() - started < 150);
});

test("Chrome's own error page is a page that did not open, not a failed command", async () => {
  const b = boot({ onFrame: reads });
  b.chrome.tabs.sendMessage = async () => {
    throw new Error("Could not establish connection. Receiving end does not exist.");
  };
  b.chrome.scripting.executeScript = async () => {
    throw new Error("Frame with ID 0 is showing error page");
  };
  const res = await b.run({ op: "look", tab_id: 7 });
  assert.equal(res.error.code, "page_failed");
});
