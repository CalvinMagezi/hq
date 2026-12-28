// Run: node --test packages/chrome-extension/test/*.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import { boot, settle } from "./harness.mjs";
import { notesView } from "../popup.js";

const context = { location: { pathname: "/abc-defg-hij" } };
vm.runInNewContext(fs.readFileSync(new URL("../meet.js", import.meta.url), "utf8"), context);
const { readBlocks, mergeText, createTranscript, closingWords, badgeState } = context.__hqMeet;

// Just enough of an element for the reader: a tag, children, text and a tag-name querySelector.
function h(tag, ...kids) {
  const children = kids.filter((k) => typeof k !== "string");
  const el = {
    tagName: tag.toUpperCase(),
    children,
    text: kids.filter((k) => typeof k === "string").join(""),
    get textContent() {
      return this.text + this.children.map((c) => c.textContent).join("");
    },
    contains(other) {
      return other === this || this.children.some((c) => c.contains(other));
    },
    querySelector(name) {
      for (const child of this.children) {
        if (child.tagName === name.toUpperCase()) return child;
        const found = child.querySelector(name);
        if (found) return found;
      }
      return null;
    },
  };
  return el;
}
const block = (who, said) => h("div", h("div", h("img"), h("span", who)), h("div", said));
const plain = (lines) => Array.from(lines, ({ who, text }) => [who, text]);

test("caption blocks are read by shape, wrapped or not, and other rows are skipped", () => {
  const region = h(
    "div",
    h("div", block("You", "Shall we start?"), block("Sam", "Yes, the budget first.")),
    block("Ada", "I will send it on Friday."),
    h("div", h("button", "Jump to the bottom")),
  );
  assert.deepEqual(
    plain(readBlocks(region)),
    [["You", "Shall we start?"], ["Sam", "Yes, the budget first."], ["Ada", "I will send it on Friday."]],
  );
  assert.equal(readBlocks(null).length, 0, "captions off");
});

test("a rewritten line keeps its place, and a trimmed one keeps its start", () => {
  assert.equal(mergeText("I want to", "I want two of them"), "I want two of them");
  const long = "First we look at the figures for the month, then at the hiring plan";
  assert.equal(
    mergeText(long, "then at the hiring plan and the office move"),
    "First we look at the figures for the month, then at the hiring plan and the office move",
  );
  assert.equal(mergeText(long, "then at the hiring plan"), long, "only the start was dropped");
});

test("a turn is one line with one id, sent again only when it changes", () => {
  const transcript = createTranscript(100);
  const el = {};
  const first = transcript.take([{ el, who: "Sam", text: "We should" }], 1);
  assert.deepEqual([first[0].id, first[0].text], [100, "We should"]);
  assert.equal(transcript.take([{ el, who: "Sam", text: "We should" }], 2).length, 0);
  const grown = transcript.take([{ el, who: "Sam", text: "We should wait" }], 3);
  assert.deepEqual([grown[0].id, grown[0].at, grown[0].text], [100, 1, "We should wait"]);
  const other = transcript.take([{ el, who: "Ada", text: "No" }], 4);
  assert.equal(other[0].id, 101, "Meet reused the block for another speaker");
});

test("a long line Meet draws again is kept once, and a short answer can repeat", () => {
  const transcript = createTranscript(100);
  const said = "I think registering the company comes first";
  assert.equal(transcript.take([{ el: {}, who: "Sam", text: said }, { el: {}, who: "Sam", text: "Yeah." }], 1).length, 2);
  const redrawn = {};
  assert.equal(transcript.take([{ el: redrawn, who: "Sam", text: said }], 2).length, 0);
  const grown = transcript.take([{ el: redrawn, who: "Sam", text: `${said}, then the rest` }], 3);
  assert.equal(grown[0].id, 100, "the redrawn block goes on with its line");
  assert.equal(transcript.take([{ el: {}, who: "Sam", text: "Yeah." }], 4).length, 1);
});

test("the end of a call says where the notes go", () => {
  assert.match(closingWords(420), /kept 420 lines.*under Meetings.*tells you/);
  assert.match(closingWords(1), /kept 1 line\./);
  assert.match(closingWords(0), /no captions/);
});

test("the badge warns when nothing is being noted or saved", () => {
  const ok = { count: 3, inCall: true, captions: true, unsaved: false };
  assert.deepEqual([badgeState(ok).warn, badgeState(ok).text], [false, "Agent HQ is taking notes (3 lines)"]);
  const off = badgeState({ ...ok, captions: false });
  assert.equal(off.warn, true, "captions turned off mid-call are not silent");
  assert.match(off.text, /nothing new is being noted.*press c/);
  assert.match(badgeState({ ...ok, count: 0 }).text, /heard nothing yet/);
  assert.match(badgeState({ ...ok, unsaved: true }).text, /not saving/);
  assert.equal(badgeState({ ...ok, inCall: false, captions: false }).warn, false, "no call, no captions to miss");
});

test("the popup offers notes only on a call or while they run", () => {
  assert.equal(notesView({ here: false, recording: false, waiting: 0 }, false).show, false);
  assert.equal(notesView({ here: true, recording: false, waiting: 0 }, false).action, "meet_start");
  const running = notesView({ here: false, recording: true, waiting: 3 }, false);
  assert.deepEqual([running.show, running.action], [true, "meet_stop"]);
  assert.match(running.line, /^3 caption lines/);
  assert.equal(notesView({ here: true, recording: false }, true).show, false, "paused");
});

const CALL = "https://meet.google.com/abc-defg-hij?authuser=0";

async function popup(h, hq_popup) {
  return new Promise((resolve) => h.listeners.popup({ hq_popup }, { id: "ext" }, resolve));
}

async function lines(h, msg, tabId = 7) {
  return new Promise((resolve) =>
    h.listeners.popup({ hq_meet: "lines", ...msg }, { id: "ext", tab: { id: tabId } }, resolve),
  );
}

const meeting = { code: "abc-defg-hij", title: "Weekly sync", started_at: 1 };
const line = (id, text) => ({ id, who: "Sam", text, at: id });
const sentLines = (h) => h.sent.filter((m) => m.type === "meet_lines");

test("lines are kept until HQ acknowledges them, and only from the tab notes were started on", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  const state = await popup(w, "meet_start");
  assert.equal(state.meet.recording, true);
  const { session } = w.store.meet_active;

  assert.equal((await lines(w, { session, meeting, lines: [line(1, "hello")] }, 8)).ok, false);
  assert.equal(sentLines(w).length, 0, "another tab is not believed");

  await lines(w, { session, meeting, lines: [line(1, "hello")] });
  const first = sentLines(w).at(-1);
  assert.equal(first.session, session);
  assert.deepEqual(first.lines.map((l) => l.text), ["hello"]);
  assert.equal(first.ended, false);
  assert.equal((await popup(w, "status")).meet.waiting, 1);

  // Rewritten before the ack arrives: the old text's ack must not drop the new one.
  await lines(w, { session, meeting, lines: [line(1, "hello all")] });
  w.deliver({ type: "meet_ack", session, batch: first.batch });
  await settle();
  assert.equal((await popup(w, "status")).meet.waiting, 1);

  await lines(w, { session, meeting, lines: [], ended: true });
  const last = sentLines(w).at(-1);
  assert.equal(last.ended, true);
  assert.equal(w.store.meet_active, undefined);
  w.deliver({ type: "meet_ack", session, batch: last.batch });
  await settle();
  assert.deepEqual(w.store.meet_pending, {});
});

test("closing the call's tab ends the meeting", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  await popup(w, "meet_start");
  const { session } = w.store.meet_active;
  w.listeners.removed(7);
  await settle();
  assert.equal(w.store.meet_active, undefined);
  assert.deepEqual([sentLines(w).at(-1).session, sentLines(w).at(-1).ended], [session, true]);
});

test("notes do not start off a call or while paused", async () => {
  const off = boot();
  await settle();
  assert.equal((await popup(off, "meet_start")).meet.recording, false);
  const paused = boot({ tab: { url: CALL } });
  await settle();
  await popup(paused, "toggle");
  assert.equal((await popup(paused, "meet_start")).meet.recording, false);
});

const loaded = (w, code, tabId = 7) =>
  new Promise((resolve) =>
    w.listeners.popup({ hq_meet: "loaded", code }, { id: "ext", tab: { id: tabId } }, resolve),
  );

test("a reloaded call page goes on with its recording", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  await popup(w, "meet_start");
  const { session } = w.store.meet_active;
  assert.equal((await loaded(w, "abc-defg-hij", 8)).session, undefined, "another tab");
  assert.equal((await loaded(w, "abc-defg-hij")).session, session);
  assert.equal(sentLines(w).some((m) => m.ended), false);
});

test("a recording left quiet too long is ended, not resumed", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  await popup(w, "meet_start");
  w.store.meet_active.heard -= 21 * 60 * 1000;
  assert.equal((await loaded(w, "abc-defg-hij")).session, undefined);
  assert.equal(w.store.meet_active, undefined);
  assert.equal(sentLines(w).at(-1).ended, true);
});

test("leaving the call's address ends the meeting", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  await popup(w, "meet_start");
  w.listeners.updated(7, { url: CALL });
  await settle();
  assert.ok(w.store.meet_active, "the same call");
  w.state.tab.url = "https://meet.google.com/landing";
  w.listeners.updated(7, { url: w.state.tab.url });
  await settle();
  assert.equal(w.store.meet_active, undefined);
  assert.equal(sentLines(w).at(-1).ended, true);
});

test("a recording left over from before a restart does not block the next one", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  await popup(w, "meet_start");
  const first = w.store.meet_active.session;
  w.state.tab.url = "https://meet.google.com/xyz-abcd-efg";
  await popup(w, "meet_start");
  assert.notEqual(w.store.meet_active.session, first);
  assert.equal(w.store.meet_active.code, "xyz-abcd-efg");
  assert.ok(sentLines(w).some((m) => m.session === first && m.ended));
});

test("the extension does not reload itself in the middle of a meeting", async () => {
  const w = boot({ tab: { url: CALL } });
  await settle();
  let reloads = 0;
  w.chrome.runtime.reload = () => (reloads += 1);
  await popup(w, "meet_start");
  w.deliver({ type: "hello_ack", expected_version: "99.0.0" });
  await settle();
  assert.equal(reloads, 0);
  await popup(w, "meet_stop");
  w.deliver({ type: "hello_ack", expected_version: "99.0.0" });
  await settle();
  assert.equal(reloads, 1);
});
