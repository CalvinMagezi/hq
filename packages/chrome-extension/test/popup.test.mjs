// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";

const { ago, lastCommandLine } = await import("../popup.js");

test("ago reads like a person would say it", () => {
  const now = 1_000_000_000;
  assert.equal(ago(now - 3_000, now), "just now");
  assert.equal(ago(now - 42_000, now), "42 s ago");
  assert.equal(ago(now - 180_000, now), "3 min ago");
  assert.equal(ago(now - 2 * 3_600_000, now), "2 h ago");
  assert.equal(ago(now - 3 * 86_400_000, now), "3 d ago");
  assert.equal(ago(now + 5_000, now), "just now", "a clock that runs behind never shows a negative time");
});

test("the last command line says the command, a plain failure reason and the time", () => {
  const now = 1_000_000_000;
  assert.equal(lastCommandLine(null, now), "none yet");
  assert.equal(lastCommandLine({ op: "look", at: now - 60_000, ok: true, code: null }, now), "Read a page, 1 min ago");
  assert.equal(
    lastCommandLine({ op: "look", at: now - 60_000, ok: false, code: "scope_not_found" }, now),
    "Read a page (nothing matched), 1 min ago",
  );
  assert.equal(
    lastCommandLine({ op: "tabs", at: now, ok: false, code: "something_odd" }, now),
    "List tabs (failed), just now",
  );
  assert.equal(lastCommandLine({ op: "new_op", at: now, ok: true, code: null }, now), "new_op, just now");
});

test("the restart hint names the place each browser keeps it", async () => {
  const { restartHint } = await import("../popup.js");
  assert.match(restartHint("chrome-extension:"), /chrome:\/\/extensions/);
  assert.match(restartHint("moz-extension:"), /Add-ons/);
});
