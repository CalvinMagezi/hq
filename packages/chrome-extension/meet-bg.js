// The worker's side of meeting notes: starts and stops the caption reader on a Meet call, and
// keeps the lines until Agent HQ says it has them, so a closed laptop lid or a restarted host
// loses nothing. Loaded by background.js, whose `sendNative` and `isPaused` it uses.
const MEET_CALL = /^https:\/\/meet\.google\.com\/[a-z]{3}-[a-z]{4}-[a-z]{3}([/?#].*)?$/;
const MEET_ACTIVE = "meet_active";
const MEET_PENDING = "meet_pending";
/** The most lines in one native message, well under Chrome's 1 MB limit. */
const MEET_BATCH = 100;
/** A reader quiet for longer than this is not resumed: HQ files a silent meeting after 30 minutes. */
const MEET_RESUME_MS = 20 * 60 * 1000;

const meetInFlight = new Map();
let meetQueue = Promise.resolve();

// One change to the stored lines at a time, or two messages would overwrite each other.
function meetLocked(work) {
  const done = meetQueue.then(work);
  meetQueue = done.catch((err) => console.warn("[hq-bridge] meeting notes:", err));
  return done;
}

async function meetActive() {
  return (await chrome.storage.local.get(MEET_ACTIVE))[MEET_ACTIVE] ?? null;
}

const meetCode = (url) => (MEET_CALL.test(url ?? "") ? new URL(url).pathname.slice(1, 13) : null);

async function meetPending() {
  return (await chrome.storage.local.get(MEET_PENDING))[MEET_PENDING] ?? {};
}

async function meetTab() {
  const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  return tab && MEET_CALL.test(tab.url ?? "") ? tab : null;
}

async function meetPopupState() {
  await meetSweep();
  const active = await meetActive();
  const pending = Object.values(await meetPending());
  return {
    here: (await meetTab()) !== null,
    recording: active !== null,
    waiting: pending.reduce((n, s) => n + Object.keys(s.lines).length, 0),
  };
}

async function meetStart() {
  if (await isPaused()) return;
  await meetSweep();
  const tab = await meetTab();
  if (!tab || (await meetActive())) return;
  const session = `m-${crypto.randomUUID()}`;
  await chrome.storage.local.set({
    [MEET_ACTIVE]: { session, tabId: tab.id, code: meetCode(tab.url), heard: Date.now() },
  });
  const ask = () => chrome.tabs.sendMessage(tab.id, { hq_meet: "start", session }, { frameId: 0 });
  try {
    try {
      await ask();
    } catch {
      // The tab was open before the extension loaded: put the reader in it now.
      await meetInject(tab.id);
      await ask();
    }
  } catch (err) {
    console.warn("[hq-bridge] meeting notes did not start:", err);
    await chrome.storage.local.remove(MEET_ACTIVE);
  }
}

const meetInject = (tabId) =>
  chrome.scripting.executeScript({ target: { tabId }, files: ["meet.js"] });

/** Ends a recording that has no reader to end it. */
async function meetEnd(active) {
  if ((await meetActive())?.session !== active.session) return;
  await meetKeep(active.session, null, [], true);
  await chrome.storage.local.remove(MEET_ACTIVE);
  await meetFlush();
}

/** After Chrome restarts, or a tab goes elsewhere, a recording may have no call left to read. */
async function meetSweep() {
  const active = await meetActive();
  if (!active) return;
  const tab = await chrome.tabs.get(active.tabId).catch(() => null);
  if (!tab || meetCode(tab.url) !== active.code) await meetEnd(active);
}

/** A reader has just been loaded in a tab. It goes on with the recording that tab was making. */
async function meetLoaded(msg, sender) {
  const active = await meetActive();
  if (!active || sender.tab?.id !== active.tabId) return {};
  if (msg.code !== active.code || Date.now() - active.heard > MEET_RESUME_MS) {
    await meetEnd(active);
    return {};
  }
  return { session: active.session };
}

/** Reloading the extension leaves the call's page with a dead reader: put a live one in. */
async function meetRevive() {
  await meetSweep();
  const active = await meetActive();
  if (active) await meetInject(active.tabId).catch(() => {});
}

async function meetStop() {
  const active = await meetActive();
  if (!active) return;
  try {
    await chrome.tabs.sendMessage(active.tabId, { hq_meet: "stop" }, { frameId: 0 });
  } catch {
    // The tab is gone or was reloaded.
  }
  // The reader's last message usually ended it; if there was no reader, end it here.
  await meetEnd(active);
}

function meetKeep(session, meeting, lines, ended) {
  return meetLocked(async () => {
    const pending = await meetPending();
    const entry = pending[session] ?? { meeting: null, lines: {}, ended: false };
    entry.meeting = meeting ?? entry.meeting;
    entry.ended = entry.ended || ended;
    entry.beat = true;
    for (const line of lines) entry.lines[line.id] = line;
    pending[session] = entry;
    await chrome.storage.local.set({ [MEET_PENDING]: pending });
  });
}

/** What the caption reader sends. Only the tab the owner started it on is believed. */
async function meetLines(msg, sender) {
  const active = await meetActive();
  if (!active || active.session !== msg.session || sender.tab?.id !== active.tabId) {
    return { ok: false };
  }
  await meetKeep(msg.session, msg.meeting, msg.lines ?? [], msg.ended === true);
  if (msg.ended) await chrome.storage.local.remove(MEET_ACTIVE);
  else await chrome.storage.local.set({ [MEET_ACTIVE]: { ...active, heard: Date.now() } });
  await meetFlush();
  return { ok: true };
}

/** Sends what Agent HQ has not acknowledged. An older host ignores it and the lines stay here. */
function meetFlush() {
  return meetLocked(async () => {
    for (const [session, entry] of Object.entries(await meetPending())) {
      const all = Object.values(entry.lines);
      const lines = all.slice(0, MEET_BATCH);
      const ended = entry.ended && all.length <= MEET_BATCH;
      if (!lines.length && !ended && !entry.beat) continue;
      const batch = crypto.randomUUID();
      // Only the latest send of a meeting can be acknowledged.
      for (const [id, sent] of meetInFlight) if (sent.session === session) meetInFlight.delete(id);
      meetInFlight.set(batch, { session, lines, ended });
      sendNative({ type: "meet_lines", session, batch, meeting: entry.meeting, lines, ended });
    }
  });
}

async function meetAck(msg) {
  const sent = meetInFlight.get(msg.batch);
  if (!sent) return;
  meetInFlight.delete(msg.batch);
  let more = false;
  await meetLocked(async () => {
    const pending = await meetPending();
    const entry = pending[sent.session];
    if (!entry) return;
    for (const line of sent.lines) {
      // A line rewritten since it was sent goes again.
      if (entry.lines[line.id]?.text === line.text) delete entry.lines[line.id];
    }
    entry.beat = false;
    const left = Object.keys(entry.lines).length;
    if (sent.ended && !left) delete pending[sent.session];
    more = left > 0;
    await chrome.storage.local.set({ [MEET_PENDING]: pending });
  });
  if (more) await meetFlush();
}

chrome.tabs.onRemoved?.addListener((tabId) => {
  void (async () => {
    if ((await meetActive())?.tabId === tabId) await meetStop();
  })();
});

chrome.tabs.onUpdated?.addListener((tabId, change) => {
  if (!change.url) return;
  void (async () => {
    const active = await meetActive();
    if (active?.tabId === tabId && meetCode(change.url) !== active.code) await meetStop();
  })();
});
