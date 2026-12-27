// What a page does while HQ acts on it, loaded into the service worker by background.js:
//
// - Its alert, confirm and prompt boxes. A real one freezes the tab until somebody clicks it, and
//   with the owner away nobody can. While a step runs they are answered in the page instead,
//   always with Cancel: saying OK to a site's own question is the owner's to do.
// - The errors it logs and the requests that failed, so "clicked" is not taken for "worked".
// - The files it downloads, so HQ can say where they landed (`host_file` can then bring one over).
//
// The two page functions run in the page's own world, where the page can see and undo them. What
// they report is page text like any other, and is treated as untrusted.

// Steps that can set a page off. Not `fill_secret`: nothing the page says travels with a password.
const WATCHED_KINDS = new Set(["click", "press", "check", "uncheck", "select", "fill", "upload"]);
const WATCH_MAX_MS = 30_000;
// How long the page stays watched after a step, for a box that follows a slow request.
const WATCH_LINGER_MS = 4000;
const WATCH_CALL_MS = 1500;
const MAX_PAGE_EVENTS = 20;
const MAX_POP_UPS = 4;
const MAX_PAGE_ERRORS = 5;
const MAX_DOWNLOADS_KEPT = 50;
const DOWNLOAD_SETTLE_MS = 3000;
const DOWNLOAD_POLL_MS = 200;

// Runs in the page. Must not use anything from this file: Chrome sends only its source.
function hqPageWatch(policy) {
  const KEY = Symbol.for("agent-hq.watch");
  window[KEY]?.stop();
  const say = (what) =>
    document.dispatchEvent(new CustomEvent("hq-page-event", { detail: JSON.stringify(what) }));
  const cut = (v) => String(v ?? "").slice(0, 300);
  const ask = (type, message) => {
    say({ kind: "dialog", type, message: cut(message) });
  };
  const native = { alert: window.alert, confirm: window.confirm, prompt: window.prompt, error: console.error };
  const mine = {
    alert: (m) => {
      ask("alert", m);
    },
    confirm: (m) => {
      ask("confirm", m);
      return false;
    },
    prompt: (m) => {
      ask("prompt", m);
      return null;
    },
    error(...args) {
      say({ kind: "error", text: cut(args.map((a) => a?.message ?? a).join(" ")) });
      return native.error.apply(this, args);
    },
  };
  window.alert = mine.alert;
  window.confirm = mine.confirm;
  window.prompt = mine.prompt;
  console.error = mine.error;
  const onError = (e) => say({ kind: "error", text: cut(e.message) });
  const onRejection = (e) =>
    say({ kind: "error", text: cut(`Unhandled rejection: ${e.reason?.message ?? e.reason}`) });
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  const watch = {
    since: performance.now(),
    timer: null,
    stop() {
      clearTimeout(watch.timer);
      // Put back only what is still ours: a page that replaced one since keeps its own.
      for (const name of ["alert", "confirm", "prompt"]) {
        if (window[name] === mine[name]) window[name] = native[name];
      }
      if (console.error === mine.error) console.error = native.error;
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onRejection);
      delete window[KEY];
    },
  };
  watch.timer = setTimeout(watch.stop, policy.maxMs);
  window[KEY] = watch;
}

// Runs in the page after a step: the requests that failed since it began, and how long to go on
// answering boxes. Each frame says where it is, so a helper is told only about its lent sites.
function hqPageWatchEnd(lingerMs) {
  const watch = window[Symbol.for("agent-hq.watch")];
  if (!watch) return null;
  clearTimeout(watch.timer);
  watch.timer = setTimeout(watch.stop, lingerMs);
  const failed = performance
    .getEntriesByType("resource")
    .filter((e) => e.startTime >= watch.since && e.responseStatus >= 400)
    .slice(-5)
    .map((e) => ({ url: String(e.name).split(/[?#]/)[0], status: e.responseStatus }));
  return { origin: location.origin, failed };
}

// What watched pages reported, by tab, until the step that caused it collects it.
const pageEvents = new Map();

function notePageEvent(tabId, frameUrl, detail) {
  let event;
  try {
    event = JSON.parse(String(detail));
  } catch (_) {
    return;
  }
  if (event?.kind !== "dialog" && event?.kind !== "error") return;
  const list = pageEvents.get(tabId) ?? [];
  const { kind, type, message, text } = event;
  const origin = originOf(frameUrl);
  if (list.length < MAX_PAGE_EVENTS) list.push({ kind, type, message, text, origin });
  pageEvents.set(tabId, list);
}

async function inPage(tabId, func, arg) {
  try {
    const run = chrome.scripting.executeScript({
      target: { tabId, allFrames: true },
      world: "MAIN",
      func,
      args: [arg],
    });
    // While a real message box is open Chrome never runs this, and never says so.
    return ((await withTimeout(run, WATCH_CALL_MS)) ?? []).flatMap((r) => r.result ?? []);
  } catch (_) {
    return [];
  }
}

async function armWatch(tabId) {
  await inPage(tabId, hqPageWatch, { maxMs: WATCH_MAX_MS });
}

function popUp(event) {
  const type = ["alert", "confirm", "prompt"].includes(event.type) ? event.type : "alert";
  const out = { type, message: eventText([{ value: String(event.message ?? "").slice(0, 300) }]) };
  if (type === "alert") return out;
  out.answered = "cancel";
  out.note = "HQ always says Cancel to a page's box. If this step needs OK, ask the owner to do it.";
  return out;
}

// The boxes and errors since the last collection, in the shape an act reply carries. `sites` is a
// helper's lent sites: what other frames said is left out.
async function collectWatch(tabId, sites) {
  const lent = (origin) => !sites || sites.has(origin);
  const frames = await inPage(tabId, hqPageWatchEnd, WATCH_LINGER_MS);
  const failed = frames.filter((f) => lent(f.origin)).flatMap((f) => f.failed ?? []);
  const events = (pageEvents.get(tabId) ?? []).filter((e) => lent(e.origin));
  pageEvents.delete(tabId);
  const popUps = events.filter((e) => e.kind === "dialog").slice(0, MAX_POP_UPS).map(popUp);
  const logged = events
    .filter((e) => e.kind === "error")
    .map((e) => eventText([{ value: String(e.text ?? "").slice(0, 300) }]));
  const requests = failed.map((f) => `HTTP ${Number(f.status) || 0} ${stripQuery(f.url)}`);
  const errors = [...new Set([...logged, ...requests])].slice(0, MAX_PAGE_ERRORS);
  return { pop_ups: popUps, page_errors: errors };
}

// ---- Downloads ----

const startedDownloads = [];
let downloadSeq = 0;
// Where each tab's last act began: a download after it is that step's, however late it starts.
const actMarks = new Map();

chrome.downloads?.onCreated.addListener((item) => {
  startedDownloads.push({
    seq: ++downloadSeq,
    id: item.id,
    origins: [originOf(item.referrer), originOf(item.finalUrl || item.url)],
  });
  if (startedDownloads.length > MAX_DOWNLOADS_KEPT) startedDownloads.shift();
});

function markAct(tabId, origin) {
  actMarks.set(tabId, { seq: downloadSeq, origin });
  return actMarks.get(tabId);
}

// The files the site a step ran on has sent since `mark`, as they stand. A download the owner
// started on some other site is not among them.
async function downloadsSince(mark) {
  const mine = startedDownloads.filter((d) => d.seq > mark.seq && d.origins.includes(mark.origin));
  const out = [];
  for (const { id } of mine) {
    const [item] = (await chrome.downloads.search({ id })) ?? [];
    if (!item) continue;
    const path = String(item.filename ?? "");
    out.push({
      name: path.split(/[/\\]/).pop() || "download",
      path,
      state: item.state,
      bytes: item.fileSize > 0 ? item.fileSize : item.totalBytes,
    });
  }
  return out;
}

// The same, giving those still arriving a short while to finish.
async function settledDownloads(mark) {
  const until = Date.now() + DOWNLOAD_SETTLE_MS;
  for (;;) {
    const found = await downloadsSince(mark);
    if (!found.some((d) => d.state === "in_progress") || Date.now() >= until) return found;
    await sleep(DOWNLOAD_POLL_MS);
  }
}
