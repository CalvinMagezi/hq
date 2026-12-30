// Agent HQ Browser Bridge (MV3 Service Worker)
//
// The same file runs in Firefox, as an event page. `tools/build-firefox.py` makes that build:
// no Native Messaging there (`firefox/link.js` stands in as `hqLink`) and no `chrome.debugger`,
// so trusted clicks and uploads are refused and screenshots come from `tabs.captureTab`.
//
// Host to extension: {type:"cmd", id, op, ...params}, op = tabs | focus | open | close | look | changes |
//                    act | act_batch | screenshot | console_errors | network_errors |
//                    describe | login_form | clear_filled.
// A result too big for one native message goes out as {type:"cmd_chunk", id, seq, data} pieces first,
// then the cmd_result carries result.chunks (the host puts them back as result.data_b64).
// Extension to host: {type:"cmd_result", id, profile_id, ok:true, result} or
//                    {type:"cmd_result", id, profile_id, ok:false, error:{code, message}}.
// The popup's Pause switch is persisted in storage and checked before every command and every
// reconnect, so a paused profile neither answers nor reconnects until the owner resumes it.
// Deterministic extension ID derived from manifest.json "key":
//   chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/

// Meeting notes from Meet's captions. Its listeners must be set as the worker starts.
// Then message boxes, page errors and downloads while HQ acts. Firefox lists them in its manifest.
if (typeof importScripts === "function") {
  importScripts("meet-bg.js");
  importScripts("watch.js");
}

const NATIVE_HOST = "online.agenthq.browser";
const KEEPALIVE_ALARM = "hq-bridge-keepalive";
const RECONNECT_ALARM = "hq-bridge-reconnect";
const BACKOFF_BASE_MS = 1000;
const BACKOFF_MAX_MS = 30000;
// Packed builds clamp chrome.alarms to a 30s minimum, so the alarm alone cannot beat the
// SW idle timeout. The `pong` the server sends in reply to each keep-alive `ping` is port
// traffic, which is what resets the idle timer.
const KEEPALIVE_PERIOD_MINUTES = 0.5;

// Native-to-extension messages are capped near 1 MiB; keep the hello well below the
// server's 900 KiB guard.
const MAX_TABS_PAYLOAD_BYTES = 700 * 1024;
const MAX_TAB_FIELD_CHARS = 512;
const DEFAULT_PAGE_CHARS = 12000;
// A page read is cut well below the native message cap; the host clamps max_chars lower still.
const MAX_PAGE_CHARS = 40000;
const MAX_HEAD_URL_CHARS = 200;
const FRAME_TIMEOUT_MS = 5000;
const DEBUGGER_TIMEOUT_MS = 10_000;

// Acting. Tier A (plain page events, no debugger infobar) is the default; Tier B attaches
// chrome.debugger for one step and always detaches.
const CDP_VERSION = "1.3";
const ACT_SETTLE_MS = 250;
const MAX_STEPS = 8;
const FRAME_ID_TOP = 0;
const NATIVE_CHUNK_CHARS = 400 * 1024;
const MAX_IMAGE_B64_CHARS = 3 * 1024 * 1024;
const SHOT_MAX_WIDTH = 900;
const SHOT_QUALITY = 55;
const SHOT_RETRY_SCALES = [1, 0.6, 0.35];
const DEFAULT_WAIT_MS = 1500;
const MAX_WAIT_MS = 8000;
const MAX_EVENTS = 30;
const MAX_EVENT_TEXT = 300;
const WHEEL_ORIGIN = { x: 200, y: 200 };
const WAIT_DEFAULT_MS = 8000;
const WAIT_MAX_MS = 15000;
const WAIT_POLL_MS = 300;
// A popup the step just before `wait` opened still counts.
const POPUP_GRACE_MS = 10000;
// How long a command gives a tab that was just opened, or just sent to another page, to arrive there.
const ARRIVE_MS = 5000;
const ARRIVE_POLL_MS = 100;
// How long a step waits for another command to be done with the tab's debugger.
const TURN_MS = 8000;
const KEY_CODES = {
  Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, " ": 32, ArrowLeft: 37, ArrowUp: 38,
  ArrowRight: 39, ArrowDown: 40, Home: 36, End: 35, PageUp: 33, PageDown: 34,
};

// Tier 3: never read a password's value or the cookies. The host refuses the same things; this
// check is the extension's own, so a host that was fooled still cannot get them.
const COOKIE_MARKERS = [
  "document.cookie", "cookiestore", "network.getcookies", "network.getallcookies", "storage.getcookies",
];
const COOKIE_KEYS = ["cookie", "cookies"];
const READ_KINDS = new Set([
  "read", "read_value", "get_value", "value", "eval", "evaluate", "script", "cookies", "get_cookies",
  "read_password",
]);
const STEP_KINDS = new Set([
  "click", "hover", "focus", "fill", "select", "check", "uncheck", "press", "scroll", "back",
  "forward", "reload", "upload", "fill_secret",
]);
// Steps that act on the tab itself, not on anything in the page.
const TAB_STEPS = new Set(["back", "forward", "reload"]);

const RESTRICTED_SCHEMES = [
  "chrome://",
  "chrome-extension://",
  "chrome-search://",
  "devtools://",
  "edge://",
  "about:",
  "view-source:",
  "chrome-untrusted://",
  "chrome-error://",
  "moz-extension://",
  "resource://",
  "https://addons.mozilla.org/",
  "https://chrome.google.com/webstore",
  "https://chromewebstore.google.com/",
];

const createdTabs = [];
const MAX_CREATED_TABS = 50;
let createdSeq = 0;
let nativePort = null;
let connectPromise = null;
let reconnectTimer = null;
const attachedTabs = new Set();
// Commands waiting their turn on a tab, so two agents working at once queue instead of failing.
const debuggerTurns = new Map();
const stepTurns = new Map();
// Tabs whose detach failed: retried by the next step on the tab and by every pause.
const stuckTabs = new Set();

async function getProfileIdentity() {
  const stored = await chrome.storage.local.get([
    "profile_id",
    "profile_label",
  ]);
  let profileId = stored.profile_id;
  let profileLabel = stored.profile_label;

  if (!profileId) {
    profileId = crypto.randomUUID();
    await chrome.storage.local.set({ profile_id: profileId });
  }
  if (!profileLabel) {
    profileLabel = `profile-${profileId.slice(0, 8)}`;
    await chrome.storage.local.set({ profile_label: profileLabel });
  }
  return { profile_id: profileId, profile_label: profileLabel };
}

const MAX_PROFILE_LABEL = 40;

// The name the owner gives this profile, so Agent HQ can tell several apart. Empty goes back to
// the made-up one.
async function renameProfile(label) {
  const clean = String(label ?? "").replace(/[\u0000-\u001f\u007f]/g, "").trim();
  await chrome.storage.local.set({ profile_label: clean.slice(0, MAX_PROFILE_LABEL) });
  if (nativePort) await sendHello();
}

async function isPaused() {
  const { paused = false } = await chrome.storage.local.get("paused");
  return paused;
}

async function setPaused(paused) {
  if (paused) await meetStop();
  await chrome.storage.local.set({ paused });
  if (paused) {
    await detachAll();
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    await chrome.alarms.clear(RECONNECT_ALARM);
    // Say why before going, so HQ can tell "paused" from "Chrome is closed".
    sendNative({ type: "bye", reason: "paused" });
    const port = nativePort;
    nativePort = null;
    try {
      port?.disconnect();
    } catch (err) {
      console.warn("[hq-bridge] disconnect failed:", err);
    }
  } else {
    await setReconnectAttempt(0);
    await connectNative();
  }
  await paintIcon();
}

// The toolbar icon says what the bridge is doing: full colour when connected, an amber pause badge
// when the owner paused it, a red slashed badge when the host is not reachable. Icons are plain
// files, so a failed paint (no action API, a missing file) never affects a command.
const ICON_SIZES = [16, 32, 48, 128];

async function paintIcon() {
  const state = (await isPaused()) ? "paused" : nativePort !== null ? "connected" : "disconnected";
  const path = Object.fromEntries(ICON_SIZES.map((n) => [n, `icons/${state}-${n}.png`]));
  try {
    await chrome.action?.setIcon({ path });
  } catch (err) {
    console.warn("[hq-bridge] icon not painted:", err);
  }
}

// What the popup shows as "last command": the op name, when, and whether it worked. Never the
// page, the address or any text, so the popup cannot leak what HQ read.
async function noteLastCommand(op, ok, code) {
  const last_command = { op: String(op ?? "").slice(0, 24), at: Date.now(), ok, code: code ?? null };
  try {
    await chrome.storage.session.set({ last_command });
  } catch (err) {
    console.warn("[hq-bridge] last command not kept:", err);
  }
}

async function popupState() {
  const { profile_id, profile_label } = await getProfileIdentity();
  const { chrome_profile = null } = await chrome.storage.local.get("chrome_profile");
  const madeUp = profile_label === `profile-${profile_id.slice(0, 8)}`;
  const { last_command = null } = await chrome.storage.session.get("last_command");
  return {
    paused: await isPaused(),
    connected: nativePort !== null,
    profile_label: madeUp && chrome_profile ? chrome_profile : profile_label,
    last_command,
    meet: await meetPopupState(),
    ...(globalThis.hqLink ? { link: { paired: await hqLink.paired() } } : {}),
    version: chrome.runtime.getManifest().version,
  };
}

async function getReconnectAttempt() {
  const { reconnect_attempt = 0 } = await chrome.storage.session.get(
    "reconnect_attempt",
  );
  return reconnect_attempt;
}

async function setReconnectAttempt(attempt) {
  await chrome.storage.session.set({ reconnect_attempt: attempt });
}

// Returns { tabs, tab_count, tabs_truncated }: fields are clipped and the list is cut off
// before its JSON size can push a message over the native messaging limit.
async function listTabsSummary() {
  const all = await chrome.tabs.query({});
  // Only HQ's own groups are named: they say which helper is working in a tab.
  const groups = new Map();
  for (const g of (await chrome.tabGroups?.query({}).catch(() => [])) ?? []) {
    if (String(g.title).startsWith("HQ ")) groups.set(g.id, g.title);
  }
  const encoder = new TextEncoder();
  const tabs = [];
  let bytes = 2;
  for (const tab of all) {
    const entry = {
      id: tab.id ?? null,
      window_id: tab.windowId ?? null,
      active: Boolean(tab.active),
      title: (tab.title ?? "").slice(0, MAX_TAB_FIELD_CHARS),
      url: (tab.url ?? "").slice(0, MAX_TAB_FIELD_CHARS),
      ...(groups.has(tab.groupId) ? { group: groups.get(tab.groupId) } : {}),
    };
    const size = encoder.encode(JSON.stringify(entry)).length + 1;
    if (bytes + size > MAX_TABS_PAYLOAD_BYTES) {
      break;
    }
    bytes += size;
    tabs.push(entry);
  }
  return {
    tabs,
    tab_count: all.length,
    tabs_truncated: tabs.length < all.length,
  };
}

function sendNative(message) {
  if (!nativePort) {
    return false;
  }
  try {
    nativePort.postMessage(message);
    return true;
  } catch (err) {
    console.warn("[hq-bridge] postMessage failed:", err);
    return false;
  }
}

// An updated hq has already rewritten these files on disk; reloading picks them up. Once per
// target version, so a host that is ahead of the files on disk cannot make this loop.
async function reloadIfStale(expected) {
  // A signed Firefox add-on is not on this disk for a reload to pick up.
  if (globalThis.hqLink || !expected || expected === chrome.runtime.getManifest().version) return;
  const { reloaded_for } = await chrome.storage.local.get("reloaded_for");
  if (reloaded_for === expected) return;
  // A reload would cut off a meeting's notes. The next connection asks again.
  if (await meetActive()) return;
  await chrome.storage.local.set({ reloaded_for: expected });
  chrome.runtime.reload();
}

async function sendHello() {
  const { profile_id, profile_label } = await getProfileIdentity();
  const summary = await listTabsSummary();
  sendNative({
    type: "hello",
    profile_id,
    profile_label,
    extension_id: chrome.runtime.id,
    version: chrome.runtime.getManifest().version,
    ...summary,
  });
}

function isRestrictedUrl(url) {
  if (!url) return false;
  const lower = url.toLowerCase();
  return RESTRICTED_SCHEMES.some((prefix) => lower.startsWith(prefix));
}

async function handleCdpProbe(msg) {
  const requestId = msg.id ?? null;
  const tabId = msg.tab_id;
  const { profile_id } = await getProfileIdentity();

  const replyError = (code, message) => {
    sendNative({
      type: "cdp_probe_result",
      id: requestId,
      profile_id,
      tab_id: tabId ?? null,
      ok: false,
      error: { code, message },
    });
  };

  if (typeof tabId !== "number" || !Number.isInteger(tabId)) {
    replyError("invalid_tab_id", "cdp_probe requires an integer tab_id");
    return;
  }

  let tab;
  try {
    tab = await chrome.tabs.get(tabId);
  } catch (err) {
    replyError("tab_not_found", String(err?.message ?? err));
    return;
  }

  if (isRestrictedUrl(tab.url)) {
    replyError(
      "restricted_tab",
      `Cannot attach chrome.debugger to restricted URL: ${tab.url}`,
    );
    return;
  }

  const target = { tabId };
  let attached = false;

  try {
    await chrome.debugger.attach(target, "1.3");
    attached = true;
    attachedTabs.add(tabId);

    const evalResult = await chrome.debugger.sendCommand(
      target,
      "Runtime.evaluate",
      {
        expression:
          "({ title: document.title, url: location.href, readyState: document.readyState })",
        returnByValue: true,
      },
    );

    if (evalResult?.exceptionDetails) {
      replyError(
        "eval_exception",
        evalResult.exceptionDetails.text ?? "Runtime.evaluate threw an exception",
      );
      return;
    }

    // Verify Input.dispatchMouseEvent readiness with a harmless mouseMoved at (0, 0).
    let inputReady = false;
    let inputError = null;
    try {
      await chrome.debugger.sendCommand(target, "Input.dispatchMouseEvent", {
        type: "mouseMoved",
        x: 0,
        y: 0,
      });
      inputReady = true;
    } catch (err) {
      inputError = String(err?.message ?? err);
    }

    sendNative({
      type: "cdp_probe_result",
      id: requestId,
      profile_id,
      tab_id: tabId,
      ok: true,
      result: {
        eval: evalResult?.result?.value ?? null,
        input_dispatch_mouse_event_ready: inputReady,
        input_error: inputError,
      },
    });
  } catch (err) {
    replyError("debugger_error", String(err?.message ?? err));
  } finally {
    // onDetach removes the tab when Chrome or the user already detached us.
    if (attached && attachedTabs.delete(tabId)) {
      try {
        await chrome.debugger.detach(target);
      } catch (detachErr) {
        console.warn("[hq-bridge] debugger.detach failed:", detachErr);
      }
    }
  }
}

function pageUrlOk(url) {
  return /^https?:\/\//i.test(url || "") && !isRestrictedUrl(url);
}

async function replyCmd(id, ok, body) {
  const { profile_id } = await getProfileIdentity();
  const data = body.result?.data_b64;
  if (typeof data === "string" && data.length > NATIVE_CHUNK_CHARS) {
    const total = Math.ceil(data.length / NATIVE_CHUNK_CHARS);
    for (let seq = 0; seq < total; seq++) {
      const piece = data.slice(seq * NATIVE_CHUNK_CHARS, (seq + 1) * NATIVE_CHUNK_CHARS);
      sendNative({ type: "cmd_chunk", id, profile_id, seq, total, data: piece });
    }
    const { data_b64: _sent, ...rest } = body.result;
    body = { ...body, result: { ...rest, chunks: total } };
  }
  sendNative({ type: "cmd_result", id, profile_id, ok, ...body });
}

class CmdError extends Error {
  constructor(code, message) {
    super(message);
    this.code = code;
  }
}

async function targetTab(tabId) {
  if (tabId === undefined || tabId === null) {
    // Android has no windows to have focused.
    const where = chrome.windows ? { active: true, lastFocusedWindow: true } : { active: true };
    const [active] = await chrome.tabs.query(where);
    if (!active) {
      throw new CmdError("tab_not_found", "no active tab");
    }
    return active;
  }
  try {
    return await chrome.tabs.get(tabId);
  } catch (err) {
    throw new CmdError("tab_not_found", String(err?.message ?? err));
  }
}

// The tab once it is on the page it was sent to. A tab opened a moment ago has no address yet, and
// one on its way elsewhere (`pendingUrl`) still shows the page it leaves. One that takes longer
// is read as it stands.
async function arrivedTab(tabId) {
  let tab = await targetTab(tabId);
  const until = Date.now() + ARRIVE_MS;
  const onItsWay = () => (tab.url ? tab.pendingUrl && tab.pendingUrl !== tab.url : tab.status === "loading");
  while (onItsWay() && Date.now() < until) {
    await sleep(ARRIVE_POLL_MS);
    tab = await targetTab(tab.id);
  }
  if (!tab.url && onItsWay()) {
    throw new CmdError("still_loading", "The page has not answered yet. Use `wait` on this tab, then try again.");
  }
  return tab;
}

class TimedOut extends Error {}

function withTimeout(promise, ms) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new TimedOut("no answer in time")), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

const UNCONFIRMED =
  "The page took the step but stopped answering, so it may have worked. It may be showing a message box, or still be working. Look at the page before you try it again; a `reload` step clears a stuck box.";

const pageBusy = () =>
  new CmdError(
    "page_busy",
    "The page is not answering. It may be showing a message box, or still be working. Use `wait`; if it stays like this, a `reload` step clears a stuck box.",
  );

// Tabs open before the extension was installed have no content script yet.
async function ensureReader(tabId) {
  try {
    await withTimeout(chrome.tabs.sendMessage(tabId, { hq: "hello" }, { frameId: 0 }), 1000);
    return;
  } catch (_) {
    // fall through to injection
  }
  try {
    // While a message box is open Chrome never runs this, and never says so.
    const injected = chrome.scripting.executeScript({
      target: { tabId, allFrames: true },
      files: ["content.js"],
    });
    await withTimeout(injected, FRAME_TIMEOUT_MS);
  } catch (err) {
    if (err instanceof TimedOut) throw pageBusy();
    const message = String(err?.message ?? err);
    if (!/error page/i.test(message)) throw err;
    throw new CmdError("page_failed", "That address did not open: Chrome is showing its own error page there.");
  }
}

// A helper's command carries the sites the owner lent it (`allowed_origins`). The host checks the
// tab before it sends; this checks the page again at the moment it is read or pressed.
const lentSites = (msg) => (Array.isArray(msg.allowed_origins) ? new Set(msg.allowed_origins) : null);

async function frameIsLent(tabId, frameId, sites) {
  const doc = await frameCall(tabId, frameId, { hq: "origin" });
  return doc?.ok === true && !doc.hq_app && sites.has(doc.origin);
}

async function assertLent(msg) {
  const sites = lentSites(msg);
  if (!sites) return;
  const tab = await targetTab(msg.tab_id);
  if (pageUrlOk(tab.url) && sites.has(originOf(tab.url))) {
    await ensureReader(tab.id);
    if (await frameIsLent(tab.id, FRAME_ID_TOP, sites)) return;
  }
  throw new CmdError("not_lent", "That tab is not on a site you were lent.");
}

// The tabs a helper opens sit in a group named for it, so the owner sees whose they are.
const helperGroups = new Map();

async function groupTab(tabId, title) {
  if (!title || !chrome.tabs.group) return;
  try {
    // Chrome stops an idle worker and this map with it; the group itself is still there by name.
    const groupId = helperGroups.get(title) ?? (await chrome.tabGroups?.query({ title }))?.[0]?.id;
    const fresh = () => chrome.tabs.group({ tabIds: [tabId] });
    const id = groupId === undefined ? await fresh() : await chrome.tabs.group({ tabIds: [tabId], groupId }).catch(fresh);
    helperGroups.set(title, id);
    await chrome.tabGroups?.update(id, { title });
  } catch (_) {
    // The group is only a label.
  }
}

async function readFrame(tabId, frameId, kind, msg, budget, more) {
  const request = {
    hq: kind,
    prefix: frameId === 0 ? "" : `f${frameId}:`,
    scope: msg.scope,
    query: msg.query,
    max_chars: budget,
    links: msg.links,
    reader: msg.reader,
    ...more,
  };
  try {
    return await withTimeout(chrome.tabs.sendMessage(tabId, request, { frameId }), FRAME_TIMEOUT_MS);
  } catch (_) {
    return null;
  }
}

function frameBlock(frameId, snap, kind) {
  const url = String(snap.url).slice(0, MAX_HEAD_URL_CHARS);
  const head = frameId === 0 ? `page ${url} "${snap.title}"` : `frame f${frameId} ${url}`;
  if (kind === "look" || snap.first) {
    return [head, ...snap.lines];
  }
  const changed = [...snap.added.map((l) => `+ ${l}`), ...snap.removed.map((l) => `- ${l}`)];
  return changed.length ? [head, ...changed] : [];
}

async function readPage(kind, msg) {
  const tab = await arrivedTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
  }
  const budget = Math.min(Number(msg.max_chars) || DEFAULT_PAGE_CHARS, MAX_PAGE_CHARS);
  await ensureReader(tab.id);
  const frames = (await chrome.webNavigation.getAllFrames({ tabId: tab.id })) ?? [];
  const ids = frames.map((f) => f.frameId).sort((a, b) => a - b);
  const out = [];
  // Which of `out` are lines of the page (not the heading over a frame): `from` counts those.
  const heads = new Set();
  let used = 0;
  let found = false;
  let truncated = false;
  let skip = kind === "look" ? Math.max(Number(msg.from) || 0, 0) : 0;
  const from = skip;
  const sites = lentSites(msg);
  for (const frameId of ids) {
    if (sites && !(await frameIsLent(tab.id, frameId, sites))) {
      continue;
    }
    const snap = await readFrame(tab.id, frameId, kind, msg, Math.max(budget - used, 0), { from: skip });
    if (!snap?.found) {
      continue;
    }
    found = true;
    truncated = truncated || snap.truncated;
    skip -= Math.min(snap.skipped ?? 0, skip);
    const block = frameBlock(frameId, snap, kind);
    if (block.length) heads.add(out.length);
    used += block.join("\n").length + 1;
    out.push(...block);
    // Nothing after a cut frame, or a later read from `next_from` would pass over its rest.
    if (used >= budget || (kind === "look" && snap.truncated)) {
      truncated = true;
      break;
    }
  }
  if (!found && msg.scope) {
    throw new CmdError("scope_not_found", `No ${msg.scope} found on this page`);
  }
  // Cut at a whole line, so a later read can start where this one stopped.
  let size = 0;
  let kept = 0;
  while (kept < out.length && size + out[kept].length <= budget) size += out[kept++].length + 1;
  const lines = out.slice(0, kept);
  const cut = truncated || kept < out.length;
  const read = lines.filter((_, i) => !heads.has(i)).length;
  const next = cut && kind === "look" && read > 0 ? { next_from: from + read } : {};
  return { tab_id: tab.id, text: lines.join("\n"), truncated: cut, ...next };
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function mentionsCookies(value) {
  if (typeof value === "string") {
    const lower = value.toLowerCase();
    return COOKIE_MARKERS.some((m) => lower.includes(m));
  }
  if (Array.isArray(value)) return value.some(mentionsCookies);
  if (value && typeof value === "object") {
    return Object.entries(value).some(
      ([k, v]) => COOKIE_KEYS.includes(k.toLowerCase()) || mentionsCookies(v),
    );
  }
  return false;
}

// Tier 3 and the step grammar, before anything touches a page.
function assertAllowed(msg) {
  const { type: _t, id: _i, op: _o, ...args } = msg;
  const steps = [msg.step, ...(Array.isArray(msg.steps) ? msg.steps : [])].filter(Boolean);
  const reads = steps.some((s) => READ_KINDS.has(String(s.kind).toLowerCase()));
  if (reads || mentionsCookies(args)) {
    throw new CmdError("blocked", "The extension never reads a password's value or the browser's cookies.");
  }
  for (const s of steps) {
    if (!STEP_KINDS.has(s.kind)) {
      throw new CmdError("invalid_params", `unknown step kind: ${s.kind}`);
    }
  }
}

function parseRef(ref) {
  const m = /^(?:f(\d+):)?(e\d+)$/.exec(String(ref ?? ""));
  if (!m) {
    throw new CmdError("invalid_params", "ref looks like e3 or f2:e5");
  }
  return { frameId: m[1] ? Number(m[1]) : FRAME_ID_TOP, ref: m[2] };
}

async function frameCall(tabId, frameId, request) {
  try {
    return await withTimeout(chrome.tabs.sendMessage(tabId, request, { frameId }), FRAME_TIMEOUT_MS);
  } catch (_) {
    return null;
  }
}

// A step in the page, told apart from the other questions because it changes something: null only
// when no reader was there to take it. A step that was taken but not answered may have worked, and
// running it again could press a button twice.
async function frameStep(tabId, frameId, step) {
  try {
    return await withTimeout(chrome.tabs.sendMessage(tabId, { hq: "act", step }, { frameId }), FRAME_TIMEOUT_MS);
  } catch (err) {
    if (/receiving end does not exist/i.test(String(err?.message ?? err))) return null;
    return { ok: false, unanswered: true, code: "unconfirmed", message: UNCONFIRMED };
  }
}

async function isCrossOriginFrame(tab, frameId) {
  if (frameId === FRAME_ID_TOP) return false;
  const frames = (await chrome.webNavigation.getAllFrames({ tabId: tab.id })) ?? [];
  const frame = frames.find((f) => f.frameId === frameId);
  try {
    return new URL(frame?.url).origin !== new URL(tab.url).origin;
  } catch (_) {
    return true;
  }
}

// Runs `fn` once everything queued on `key` before it is done, waiting at most `ms` for that.
async function inTurn(turns, key, ms, busy, fn) {
  const before = turns.get(key) ?? Promise.resolve();
  let done;
  const mine = new Promise((resolve) => (done = resolve));
  const last = before.then(() => mine);
  turns.set(key, last);
  try {
    await withTimeout(before, ms).catch(() => {
      throw busy();
    });
    return await fn();
  } finally {
    done();
    void last.then(() => {
      if (turns.get(key) === last) turns.delete(key);
    });
  }
}

const noDebugger = (what) =>
  new CmdError("unsupported_here", `${what} needs Chrome: this browser gives an extension no debugger.`);

const debuggerBusy = () =>
  new CmdError("debugger_busy", "another Agent HQ step is still using the debugger on this tab");

// Tier B. One attach per call, and a detach in `finally` whether the step worked, threw or the
// owner closed the tab. Chrome's own onDetach (infobar dismissed, tab closed) already cleared the id.
async function withDebugger(tabId, fn) {
  return await inTurn(debuggerTurns, tabId, TURN_MS, debuggerBusy, () => attached(tabId, fn));
}

async function attached(tabId, fn) {
  // A command whose turn timed out may still hold it.
  if (attachedTabs.has(tabId)) throw debuggerBusy();
  await detachTab(tabId);
  const target = { tabId };
  try {
    await chrome.debugger.attach(target, CDP_VERSION);
  } catch (err) {
    throw new CmdError("debugger_unavailable", String(err?.message ?? err));
  }
  attachedTabs.add(tabId);
  try {
    // Pause can land while the attach is pending, before detachAll could see this tab.
    if (await isPaused()) throw new CmdError("paused", "the extension was paused");
    return await fn(target);
  } finally {
    await detachTab(tabId);
  }
}

// Tracking is dropped only once Chrome confirms the detach, so a failure stays visible to
// detachAll and to the next call instead of leaving an untracked session on the tab.
async function detachTab(tabId) {
  if (!attachedTabs.delete(tabId) && !stuckTabs.has(tabId)) return;
  try {
    await chrome.debugger.detach({ tabId });
    stuckTabs.delete(tabId);
  } catch (err) {
    stuckTabs.add(tabId);
    console.warn("[hq-bridge] debugger.detach failed:", err);
  }
}

async function detachAll() {
  for (const tabId of new Set([...attachedTabs, ...stuckTabs])) await detachTab(tabId);
}

async function cdp(target, method, params) {
  try {
    return await withTimeout(chrome.debugger.sendCommand(target, method, params), DEBUGGER_TIMEOUT_MS);
  } catch (err) {
    throw err instanceof TimedOut ? pageBusy() : err;
  }
}

// Where an iframe's origin sits in the top page, so a point inside the frame can be aimed at.
// `point` is where the click lands inside the frame; a frame that is not on top there, or that
// shares its address with another, is refused, never guessed.
async function frameOffset(tabId, frameId, point = null) {
  const frames = (await chrome.webNavigation.getAllFrames({ tabId })) ?? [];
  let offset = { x: 0, y: 0 };
  let current = frames.find((f) => f.frameId === frameId);
  while (current && current.frameId !== FRAME_ID_TOP) {
    const rect = await frameCall(tabId, current.parentFrameId, {
      hq: "iframe_rect",
      url: current.url,
      ...(point ? { px: point.x + offset.x, py: point.y + offset.y } : {}),
    });
    if (rect?.code === "ambiguous_frame") {
      throw new CmdError("ambiguous_frame", rect.message);
    }
    if (!rect?.ok) {
      throw new CmdError("frame_not_found", "could not place the frame on the page");
    }
    if (rect.covered) {
      throw new CmdError("target_covered", "something on the page covers that frame, so a click would land on it instead");
    }
    offset = { x: offset.x + rect.x, y: offset.y + rect.y };
    current = frames.find((f) => f.frameId === current.parentFrameId);
  }
  return offset;
}

// The debugger is handed the file input itself, as an object from this extension's own world in
// the page (the reader holds it under a random token). Nothing is written on the document, so the
// page has no marker to copy or move between the check and the choice of files.
async function cdpUpload(tab, frameId, step, target) {
  const token = crypto.randomUUID();
  const held = await frameCall(tab.id, frameId, { hq: "hold_upload", ref: step.ref, token });
  if (!held?.ok) {
    throw new CmdError(held?.code ?? "not_found", held?.message ?? "the frame did not answer");
  }
  const worlds = [];
  const ours = `chrome-extension://${chrome.runtime.id}`;
  const onEvent = (source, method, params) => {
    const context = params?.context;
    if (source.tabId !== tab.id || method !== "Runtime.executionContextCreated") return;
    if (context?.auxData?.type === "isolated" && context.origin === ours) worlds.push(context.id);
  };
  chrome.debugger.onEvent.addListener(onEvent);
  try {
    await cdp(target, "Runtime.enable");
    const expression = `globalThis.__hqUpload?.(${JSON.stringify(token)}) ?? null`;
    let objectId = null;
    // One world per frame; only the one holding the token answers with a node.
    for (const contextId of worlds) {
      const out = await cdp(target, "Runtime.evaluate", { contextId, expression }).catch(() => null);
      if (out?.result?.subtype === "node") {
        objectId = out.result.objectId;
        break;
      }
    }
    if (!objectId) throw new CmdError("not_found", "the file input could not be found");
    await cdp(target, "DOM.setFileInputFiles", { files: step.files, objectId });
  } finally {
    chrome.debugger.onEvent.removeListener(onEvent);
    await cdp(target, "Runtime.disable").catch(() => {});
    await frameCall(tab.id, frameId, { hq: "drop_upload", token });
  }
}

// Moving the pointer runs the page's hover code, which can slide something else under it: the
// control is looked at again (`stillThere`) before the button goes down.
async function cdpClickAt(target, x, y, kind, stillThere) {
  await cdp(target, "Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  if (kind === "hover") return;
  await stillThere();
  const button = { button: "left", clickCount: 1, x, y };
  await cdp(target, "Input.dispatchMouseEvent", { type: "mousePressed", ...button });
  await cdp(target, "Input.dispatchMouseEvent", { type: "mouseReleased", ...button });
}

// "Meta+K" and the like. Such a shortcut goes to the page as events, never through the debugger,
// where the browser itself might act on it (close the tab, open a window).
const SHORTCUT = /^((shift|alt|option)\+)*(control|ctrl|meta|cmd|command)\+./i;
// The debugger's bits for the other keys that can be held down.
const HELD_BITS = { alt: 1, option: 1, shift: 8 };

async function cdpKey(target, combo) {
  if (SHORTCUT.test(combo)) {
    throw new CmdError("unsupported_trusted", "a shortcut has no trusted form; run it without trusted");
  }
  const parts = String(combo).split("+");
  let modifiers = 0;
  while (parts.length > 1 && Object.hasOwn(HELD_BITS, parts[0].toLowerCase())) {
    modifiers |= HELD_BITS[parts.shift().toLowerCase()];
  }
  const key = parts.join("+");
  const code = KEY_CODES[key] ?? (key.length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
  const base = { key, windowsVirtualKeyCode: code, nativeVirtualKeyCode: code, modifiers };
  const text = key.length === 1 ? key : key === "Enter" ? "\r" : undefined;
  await cdp(target, "Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...base, text });
  await cdp(target, "Input.dispatchKeyEvent", { type: "keyUp", ...base });
}

// Focus the approved control and prove it has focus before any trusted input goes out. Any
// refusal or silence from the page aborts the step: nothing is typed on a guess.
async function focusAndConfirm(tabId, frameId, step, kind = "focus") {
  const focused = await frameCall(tabId, frameId, { hq: "act", step: { kind, ref: step.ref, sensitive: step.sensitive } });
  if (!focused?.ok) throw new CmdError(focused?.code ?? "step_failed", focused?.message ?? "the frame did not answer");
  const confirmed = await frameCall(tabId, frameId, { hq: "confirm_focus", ref: step.ref, sensitive: step.sensitive });
  if (!confirmed?.ok) throw new CmdError(confirmed?.code ?? "focus_mismatch", confirmed?.message ?? "the frame did not answer");
}

async function confirmFocusOnly(tabId, frameId, step) {
  const confirmed = await frameCall(tabId, frameId, {
    hq: "confirm_focus", ref: step.ref, sensitive: step.sensitive, typing: step.kind === "fill",
  });
  if (!confirmed?.ok) throw new CmdError(confirmed?.code ?? "focus_mismatch", confirmed?.message ?? "the frame did not answer");
}

const POINT_KINDS = new Set(["click", "hover", "check", "uncheck", "scroll"]);

async function cdpStep(tab, frameId, step) {
  return await withDebugger(tab.id, async (target) => {
    if (step.kind === "upload") {
      return await cdpUpload(tab, frameId, step, target);
    }
    if (step.kind === "press") {
      if (step.ref) await focusAndConfirm(tab.id, frameId, step);
      // The page applies the same approval rule to a real keystroke as to a synthetic one.
      const check = await frameCall(tab.id, frameId, {
        hq: "act", step: { kind: "press", ref: step.ref, key: step.key, sensitive: step.sensitive, dry: true },
      });
      if (!check?.ok) throw new CmdError(check?.code ?? "step_failed", check?.message ?? "the frame did not answer");
      if (step.ref) await confirmFocusOnly(tab.id, frameId, step);
      return await cdpKey(target, step.key);
    }
    if (step.kind === "scroll" && !step.ref) {
      return await cdp(target, "Input.dispatchMouseEvent", {
        type: "mouseWheel", ...WHEEL_ORIGIN, deltaX: step.dx ?? 0, deltaY: step.dy ?? 0,
      });
    }
    const spot = await frameCall(tab.id, frameId, { hq: "locate", ref: step.ref, kind: step.kind });
    if (!spot?.ok) {
      throw new CmdError(spot?.code ?? "not_found", spot?.message ?? "the frame did not answer");
    }
    if (spot.sensitive && step.sensitive !== true) {
      throw new CmdError("approval_required", `${spot.sensitive} needs the owner's approval`);
    }
    // Only a step that aims at a point needs the point checked: where the frame sits and whether
    // anything covers the control. Focus and fill go through the frame, not through coordinates.
    let x = 0;
    let y = 0;
    if (POINT_KINDS.has(step.kind)) {
      if (spot.covered) {
        const what = spot.cover ? ` (${spot.cover})` : "";
        const where = spot.href ? `. It is a link to ${spot.href}: use \`open\` with that address` : "";
        throw new CmdError("target_covered", `another element${what} covers that control, so a click on it would land elsewhere${where}`);
      }
      const off = await frameOffset(tab.id, frameId, { x: spot.x, y: spot.y });
      x = spot.x + off.x;
      y = spot.y + off.y;
    }
    const stillThere = async () => {
      const now = await frameCall(tab.id, frameId, { hq: "locate", ref: step.ref });
      if (!now?.ok || now.covered || now.x !== spot.x || now.y !== spot.y) {
        throw new CmdError("target_covered", "the control moved or was covered as the pointer reached it");
      }
      if (now.sensitive && step.sensitive !== true) {
        throw new CmdError("approval_required", `${now.sensitive} needs the owner's approval`);
      }
      const off = await frameOffset(tab.id, frameId, { x: now.x, y: now.y });
      if (now.x + off.x !== x || now.y + off.y !== y) {
        throw new CmdError("target_covered", "the frame moved as the pointer reached it");
      }
    };
    switch (step.kind) {
      case "click":
      case "hover":
        return await cdpClickAt(target, x, y, step.kind, stillThere);
      case "check":
      case "uncheck":
        if (spot.checked !== (step.kind === "check")) await cdpClickAt(target, x, y, "click", stillThere);
        return;
      case "scroll":
        return await cdp(target, "Input.dispatchMouseEvent", {
          type: "mouseWheel", x, y, deltaX: step.dx ?? 0, deltaY: step.dy ?? 0,
        });
      case "focus":
        return await frameCall(tab.id, frameId, { hq: "act", step: { kind: "focus", ref: step.ref, sensitive: step.sensitive } });
      case "fill":
        await focusAndConfirm(tab.id, frameId, step, "select_all");
        // Focus is proven again at the last moment before the text goes out, and once more after,
        // so a page that moves focus in between is caught: nothing further is typed, and the step
        // fails instead of reporting success.
        await confirmFocusOnly(tab.id, frameId, step);
        await cdp(target, "Input.insertText", { text: step.text ?? "" });
        return await confirmFocusOnly(tab.id, frameId, step);
      default:
        throw new CmdError("unsupported_trusted", `${step.kind} has no trusted form; run it without trusted`);
    }
  });
}

function mergeDiff(into, piece) {
  for (const key of ["added", "removed", "dialogs"]) {
    into[key].push(...(piece?.[key] ?? []));
  }
  into.more += piece?.more ?? 0;
}

function originOf(url) {
  try {
    return new URL(String(url)).origin;
  } catch (_) {
    return null;
  }
}

// The host names the origin the owner's card covered. The tab's address and the document the top
// frame holds must both still be on it before a step is dispatched, so a navigation between the
// host's check and this step cannot carry the approval to another site. Fails closed.
async function assertApprovedOrigin(tabId, expected) {
  const fresh = await targetTab(tabId);
  if (originOf(fresh.url) !== expected) {
    throw new CmdError("origin_mismatch", "The tab is on a different site than the owner approved.");
  }
  const doc = await frameCall(tabId, FRAME_ID_TOP, { hq: "origin" });
  if (!doc?.ok || doc.origin !== expected) {
    throw new CmdError("origin_mismatch", "The page in the tab is on a different site than the owner approved.");
  }
  return doc;
}

async function actStep(tab, step, expectOrigin, sites) {
  const { frameId, ref } = step.ref ? parseRef(step.ref) : { frameId: FRAME_ID_TOP, ref: undefined };
  const local = { ...step, ref };
  if (step.kind === "reload" && !sites && (await isStuck(tab.id))) {
    // A page behind a message box answers nothing, and loading it again is what clears the box.
    if (originOf((await targetTab(tab.id)).url) !== expectOrigin) {
      throw new CmdError("origin_mismatch", "The tab is on a different site than the owner approved.");
    }
    return await tabStep(tab.id, step.kind);
  }
  await ensureReader(tab.id);
  const doc = await assertApprovedOrigin(tab.id, expectOrigin);
  if (sites && !(await frameIsLent(tab.id, frameId, sites))) {
    throw new CmdError("not_lent", "That part of the page is from a site you were not lent.");
  }
  if (doc.hq_app && step.kind !== "scroll") {
    throw new CmdError("hq_own_page", "This is HQ's own app. HQ reads it but never presses or types in it.");
  }
  if (step.kind === "fill_secret") return await secretStep(tab.id, frameId, local);
  if (TAB_STEPS.has(step.kind)) return await tabStep(tab.id, step.kind);
  await frameCall(tab.id, frameId, { hq: "act_begin" });
  const watched = WATCHED_KINDS.has(step.kind);
  if (watched) await armWatch(tab.id);
  let tier = "A";
  let res = null;
  const shortcut = step.kind === "press" && SHORTCUT.test(step.key ?? "");
  const direct =
    !shortcut &&
    (step.trusted === true || step.kind === "upload" || (await isCrossOriginFrame(tab, frameId)));
  if (direct && !chrome.debugger) {
    // Without a debugger these are refused, not tried the weaker way.
    const err = noDebugger("A trusted click, an upload or a step in another site's frame");
    res = { ok: false, code: err.code, message: err.message };
  } else if (!direct) {
    res = await frameStep(tab.id, frameId, local);
    // Nothing more to ask of a page that is not answering.
    if (res?.unanswered) return { tier, res, diff: null, watch: await collectWatch(tab.id, sites) };
  }
  if (!chrome.debugger) {
    res ??= { ok: false, code: "not_found", message: "the frame did not answer" };
  } else if (direct || res === null || res.retry_trusted) {
    tier = "B";
    try {
      await cdpStep(tab, frameId, local);
      res = { ok: true };
    } catch (err) {
      res = { ok: false, code: err.code ?? "step_failed", message: String(err?.message ?? err) };
    }
  }
  await sleep(ACT_SETTLE_MS);
  await loaded(tab.id);
  const watch = watched ? await collectWatch(tab.id, sites) : null;
  const diff = await frameCall(tab.id, frameId, { hq: "act_end" });
  // The reader that took the "before" picture is gone, so the page was loaded again.
  if (diff?.code === "no_baseline" && res.ok) res = { ...res, note: RELOADED };
  return { tier, res, diff: diff?.ok ? diff : null, watch };
}

const RELOADED = "the page loaded anew: `look` before the next step";

async function isStuck(tabId) {
  try {
    await withTimeout(chrome.tabs.sendMessage(tabId, { hq: "hello" }, { frameId: FRAME_ID_TOP }), 1000);
    return false;
  } catch (err) {
    return err instanceof TimedOut;
  }
}

// Waits for a page a step sent somewhere to finish arriving, so the next read is of that page.
async function loaded(tabId) {
  const until = Date.now() + ARRIVE_MS;
  for (;;) {
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    if (!tab || tab.status !== "loading" || Date.now() >= until) return;
    await sleep(ARRIVE_POLL_MS);
  }
}

async function tabStep(tabId, kind) {
  const go = { back: "goBack", forward: "goForward", reload: "reload" }[kind];
  try {
    await chrome.tabs[go](tabId);
  } catch (err) {
    const res = { ok: false, code: "no_history", message: String(err?.message ?? err) };
    return { tier: "A", res, diff: null };
  }
  await sleep(ACT_SETTLE_MS);
  await loaded(tabId);
  return { tier: "A", res: { ok: true, note: RELOADED }, diff: null };
}

// A saved login is typed by the page reader, which checks the field, the frame and the form's
// target and writes in one go. There is no before and after read, so no page text travels with
// a step that typed a secret, and the value is kept nowhere here.
async function secretStep(tabId, frameId, step) {
  const res = await frameCall(tabId, frameId, {
    hq: "secret_fill", ref: step.ref, field: step.field, value: step.value, allow: step.allow_origins,
  });
  await sleep(ACT_SETTLE_MS);
  return { tier: "A", res: res ?? { ok: false, code: "step_failed", message: "the frame did not answer" }, diff: null };
}

// The role and name of controls, for the owner's card.
async function describeControls(msg) {
  const tab = await targetTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
  }
  await ensureReader(tab.id);
  const controls = [];
  for (const ref of (Array.isArray(msg.refs) ? msg.refs : []).slice(0, MAX_STEPS)) {
    const at = parseRef(ref);
    const found = await frameCall(tab.id, at.frameId, { hq: "describe", ref: at.ref });
    if (found?.ok) controls.push({ ref, role: found.role, name: found.name });
  }
  return { tab_id: tab.id, controls };
}

// Where a saved login would go on a tab, for the owner's "Sign in" button: the first frame on one
// of the login's sites with a password box, else the first that asks for the account name.
async function loginForm(msg) {
  const tab = await targetTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
  }
  await ensureReader(tab.id);
  const frames = (await chrome.webNavigation.getAllFrames({ tabId: tab.id })) ?? [];
  const found = [];
  let problem = null;
  for (const frameId of frames.map((f) => f.frameId).sort((a, b) => a - b)) {
    const form = await frameCall(tab.id, frameId, { hq: "login_form", allow: msg.allow });
    if (!form?.ok) continue;
    problem = problem ?? form.problem ?? null;
    if (!form.username && !form.password) continue;
    const at = (ref) => (ref && frameId !== FRAME_ID_TOP ? `f${frameId}:${ref}` : (ref ?? null));
    found.push({ username: at(form.username), password: at(form.password), submit: at(form.submit) });
  }
  const best = found.find((f) => f.password) ?? found[0];
  return { tab_id: tab.id, problem, username: null, password: null, submit: null, ...best };
}

async function clearFilled(msg) {
  const tab = await targetTab(msg.tab_id);
  await everyFrame(tab.id, { hq: "secret_clear" });
  return { tab_id: tab.id };
}

async function runSteps(msg, steps) {
  const expectOrigin = typeof msg.expect_origin === "string" ? originOf(msg.expect_origin) : null;
  if (!expectOrigin || expectOrigin !== msg.expect_origin) {
    throw new CmdError("invalid_params", "act needs `expect_origin`, the site the owner approved");
  }
  const tab = await targetTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot act on this kind of page: ${tab.url}`);
  }
  const sites = lentSites(msg);
  const mark = createdSeq;
  const downloadMark = markAct(tab.id, expectOrigin);
  const seen = { pop_ups: [], page_errors: [] };
  const diff = { added: [], removed: [], dialogs: [], more: 0 };
  const report = [];
  let failure = null;
  for (const step of steps) {
    if (await isPaused()) {
      throw new CmdError("paused", "The owner paused the Agent HQ extension.");
    }
    // One step at a time on a tab: two at once would mix up what each of them changed.
    const tabBusy = () => new CmdError("tab_busy", "another step is still running on this tab");
    const { tier, res, diff: piece, watch } = await inTurn(stepTurns, tab.id, TURN_MS, tabBusy, async () => {
      // The pause may have come while this step waited for its turn.
      if (await isPaused()) throw new CmdError("paused", "The owner paused the Agent HQ extension.");
      return await actStep(tab, step, expectOrigin, sites);
    });
    mergeDiff(diff, piece);
    seen.pop_ups.push(...(watch?.pop_ups ?? []));
    seen.page_errors.push(...(watch?.page_errors ?? []));
    const entry = { kind: step.kind, ref: step.ref ?? null, tier, ok: res.ok === true };
    if (res.note) entry.note = res.note;
    if (!entry.ok) {
      entry.code = res.code ?? "step_failed";
      entry.message = res.message ?? "the step did not run";
      failure = entry;
    }
    report.push(entry);
    if (failure) break;
  }
  const after = await chrome.tabs.get(tab.id).catch(() => null);
  const popups = createdTabs
    .filter((c) => c.seq > mark && c.tab.openerTabId === tab.id)
    .map((c) => c.tab)
    .map((t) => ({ tab_id: t.id, url: String(t.pendingUrl || t.url || "").slice(0, MAX_TAB_FIELD_CHARS) }))
    .map((p) => (sites && !sites.has(originOf(p.url)) ? { ...p, url: "" } : p));
  // A helper is never told what landed on the owner's disk.
  const downloads = sites || !chrome.downloads ? [] : await settledDownloads(downloadMark);
  // A step that led a helper's tab off the lent sites hands back nothing the new page said.
  const strayed = Boolean(sites && after && !sites.has(originOf(after.url)));
  if (strayed) {
    diff.added = [];
    diff.removed = [];
    diff.dialogs = [];
    seen.pop_ups = [];
    seen.page_errors = [];
  }
  const extra = Object.fromEntries(
    Object.entries({ ...seen, downloads }).filter(([, list]) => list.length > 0),
  );
  return {
    tab_id: tab.id,
    ok: failure === null,
    error: failure ? { code: failure.code, message: failure.message } : undefined,
    steps: report,
    skipped: steps.length - report.length,
    diff: {
      url: after && !strayed && after.url !== tab.url ? { from: tab.url, to: after.url } : null,
      added: diff.added.slice(0, MAX_EVENTS),
      removed: diff.removed.slice(0, MAX_EVENTS),
      dialogs: diff.dialogs.slice(0, MAX_EVENTS),
      popups,
      more: diff.more,
      ...extra,
    },
  };
}

async function actCommand(msg) {
  if (msg.op === "act") {
    return await runSteps(msg, [msg.step]);
  }
  const steps = Array.isArray(msg.steps) ? msg.steps : [];
  if (steps.length === 0 || steps.length > MAX_STEPS) {
    throw new CmdError("invalid_params", `act_batch needs one to ${MAX_STEPS} steps`);
  }
  return await runSteps(msg, steps);
}

// `beyond` lets a clip reach parts of the page that are scrolled out of view.
async function shootOnce(target, clip, scale, beyond) {
  const shot = await cdp(target, "Page.captureScreenshot", {
    format: "jpeg",
    quality: SHOT_QUALITY,
    clip: { ...clip, scale },
    captureBeyondViewport: beyond,
  });
  return shot.data;
}

async function everyFrame(tabId, request) {
  const frames = (await chrome.webNavigation.getAllFrames({ tabId })) ?? [];
  await Promise.all(frames.map((f) => frameCall(tabId, f.frameId, request)));
}

async function screenshot(msg) {
  const tab = await arrivedTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot capture this kind of page: ${tab.url}`);
  }
  await ensureReader(tab.id);
  // Masked only once it is this command's turn: the one before takes its own mask off when done.
  const masked = async (take) => {
    await everyFrame(tab.id, { hq: "shot_mask" });
    try {
      return await take();
    } finally {
      await everyFrame(tab.id, { hq: "shot_unmask" });
    }
  };
  if (!chrome.debugger) {
    return await inTurn(debuggerTurns, tab.id, TURN_MS, debuggerBusy, () => masked(() => captureTabShot(msg, tab)));
  }
  return await withDebugger(tab.id, (target) => masked(() => captureScreenshot(msg, tab, target)));
}

// Firefox's own capture: it takes a tab, shown or not, and a part of the page given in page points.
async function captureTabShot(msg, tab) {
  const [{ result: view }] = await chrome.scripting.executeScript({
    target: { tabId: tab.id },
    func: () => ({ x: scrollX, y: scrollY, width: innerWidth, height: innerHeight }),
  });
  const clip = msg.clip ?? view;
  const fit = Math.min(1, SHOT_MAX_WIDTH / clip.width);
  for (const shrink of SHOT_RETRY_SCALES) {
    const scale = fit * shrink;
    const url = await chrome.tabs.captureTab(tab.id, {
      format: "jpeg",
      quality: SHOT_QUALITY,
      rect: { x: clip.x, y: clip.y, width: clip.width, height: clip.height },
      scale,
    });
    const data = url.slice(url.indexOf(",") + 1);
    if (data.length <= MAX_IMAGE_B64_CHARS) {
      return {
        tab_id: tab.id, mime: "image/jpeg", data_b64: data,
        width: Math.round(clip.width * scale), height: Math.round(clip.height * scale),
      };
    }
  }
  throw new CmdError("image_too_large", "the screenshot is too large: clip a smaller area");
}

async function captureScreenshot(msg, tab, target) {
  const metrics = await cdp(target, "Page.getLayoutMetrics");
  const view = metrics.cssVisualViewport ?? metrics.visualViewport;
  const clip = msg.clip ?? {
    x: view.pageX, y: view.pageY, width: view.clientWidth, height: view.clientHeight,
  };
  const fit = Math.min(1, SHOT_MAX_WIDTH / clip.width);
  for (const shrink of SHOT_RETRY_SCALES) {
    const data = await shootOnce(target, clip, fit * shrink, Boolean(msg.clip));
    if (data.length <= MAX_IMAGE_B64_CHARS) {
      const scale = fit * shrink;
      return {
        tab_id: tab.id, mime: "image/jpeg", data_b64: data,
        width: Math.round(clip.width * scale), height: Math.round(clip.height * scale),
      };
    }
  }
  throw new CmdError("image_too_large", "the screenshot is too large: clip a smaller area");
}

// Console and exception text is free to read, so anything shaped like a secret is cut out first:
// JWTs, bearer values, key=value pairs naming a secret, and long opaque runs.
const SECRET_PATTERNS = [
  /eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]*/g,
  /\bbearer\s+[\w.~+/=-]+/gi,
  /\b(pass(word|wd)?|secret|token|api[_-]?key|auth(orization)?|session|cvv|pin)\b\s*[:=]\s*\S+/gi,
  /[A-Za-z0-9_\-+/=]{24,}/g,
];
const REDACTED = "[redacted]";

function redactSecrets(text) {
  return SECRET_PATTERNS.reduce((out, re) => out.replace(re, REDACTED), text);
}

function eventText(args) {
  const text = redactSecrets(
    (args ?? []).map((a) => a.value ?? a.description ?? a.type).join(" ").slice(0, MAX_EVENT_TEXT),
  );
  return /cookie/i.test(text) ? "[hidden: mentions cookies]" : text;
}

// Query and fragment go, and so does any path segment that looks like an opaque token.
function stripQuery(url) {
  const bare = String(url ?? "").split(/[?#]/)[0].slice(0, MAX_EVENT_TEXT);
  return bare
    .split("/")
    .map((seg) => (/^[A-Za-z0-9_\-+=.]{20,}$/.test(seg) && /\d/.test(seg) ? REDACTED : seg))
    .join("/");
}

async function listenOnTab(msg, domain, collect) {
  const tab = await targetTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
  }
  const wait = Math.min(Math.max(Number(msg.wait_ms) || 0, 0), MAX_WAIT_MS);
  return await withDebugger(tab.id, async (target) => {
    const seen = [];
    const onEvent = (source, method, params) => {
      if (source.tabId === tab.id && seen.length < MAX_EVENTS) collect(method, params, seen);
    };
    chrome.debugger.onEvent.addListener(onEvent);
    try {
      await cdp(target, `${domain}.enable`);
      await sleep(wait);
    } finally {
      chrome.debugger.onEvent.removeListener(onEvent);
      await cdp(target, `${domain}.disable`).catch(() => {});
    }
    return { tab, seen };
  });
}

async function consoleErrors(msg) {
  if (!chrome.debugger) throw noDebugger("Reading the console (use the `page_errors` an act step returns)");
  const { tab, seen } = await listenOnTab(msg, "Runtime", (method, params, out) => {
    if (method === "Runtime.consoleAPICalled" && ["error", "assert"].includes(params.type)) {
      out.push({ type: params.type, text: eventText(params.args) });
    } else if (method === "Runtime.exceptionThrown") {
      const d = params.exceptionDetails ?? {};
      out.push({ type: "exception", text: eventText([{ value: d.exception?.description ?? d.text }]) });
    }
  });
  return { tab_id: tab.id, errors: seen };
}

async function networkErrors(msg) {
  // With no debugger to listen with, what the page itself remembers is all there is.
  const listen = chrome.debugger
    ? listenOnTab(msg, "Network", (method, params, out) => {
        const res = params.response;
        if (method === "Network.responseReceived" && res?.status >= 400) {
          out.push({ url: stripQuery(res.url), status: res.status, type: params.type });
        } else if (method === "Network.loadingFailed") {
          out.push({ failed: String(params.errorText ?? "").slice(0, 80), type: params.type });
        }
      })
    : arrivedTab(msg.tab_id).then(async (tab) => {
        if (!pageUrlOk(tab.url)) throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
        await ensureReader(tab.id);
        return { tab, seen: [] };
      });
  const { tab, seen } = await listen;
  const earlier = await frameCall(tab.id, FRAME_ID_TOP, { hq: "resource_errors" });
  return { tab_id: tab.id, errors: [...seen, ...(earlier?.errors ?? [])].slice(0, MAX_EVENTS) };
}

// Waits for a page to reach a state, so a sign-in redirect or a popup is not guessed at with
// repeated reads. Every condition given must hold; with none, the tab has finished loading.
async function waitFor(msg) {
  const tab = await targetTab(msg.tab_id);
  const limit = Math.min(Number(msg.timeout_ms) || WAIT_DEFAULT_MS, WAIT_MAX_MS);
  const started = Date.now();
  const since = started - POPUP_GRACE_MS;
  // Since the last act on this tab, so a file that took the server a while is still found.
  const fileMark = msg.download
    ? (actMarks.get(tab.id) ?? markAct(tab.id, originOf(tab.url)))
    : null;
  let downloads;
  for (;;) {
    if (await isPaused()) throw new CmdError("paused", "The owner paused the Agent HQ extension.");
    const now = await targetTab(tab.id);
    const popup = createdTabs.find((c) => c.at >= since && c.tab.openerTabId === tab.id);
    const sites = lentSites(msg);
    // A helper is told nothing about an address off its lent sites.
    const url = !sites || sites.has(originOf(now.url)) ? String(now.url ?? "") : "";
    let met = true;
    if (fileMark) {
      downloads = sites || !chrome.downloads ? [] : await downloadsSince(fileMark);
      met = downloads.some((d) => d.state === "complete");
    }
    if (met && msg.url_contains) met = url.includes(msg.url_contains);
    if (met && msg.new_tab) met = Boolean(popup);
    if (met && (msg.text || msg.gone_text)) {
      met = false;
      if (pageUrlOk(url)) {
        await ensureReader(tab.id).catch(() => {});
        if (sites && !(await frameIsLent(tab.id, FRAME_ID_TOP, sites))) {
          await sleep(WAIT_POLL_MS);
          if (Date.now() - started < limit) continue;
          return { tab_id: tab.id, met: false, waited_ms: Date.now() - started, url: "" };
        }
        const has = async (text) => (await frameCall(tab.id, FRAME_ID_TOP, { hq: "has_text", text }));
        const want = msg.text ? await has(msg.text) : { ok: true, found: true };
        const gone = msg.gone_text ? await has(msg.gone_text) : { ok: true, found: false };
        met = want?.ok === true && want.found && gone?.ok === true && !gone.found;
      }
    }
    if (met && !fileMark && !msg.url_contains && !msg.new_tab && !msg.text && !msg.gone_text) {
      met = now.status !== "loading";
    }
    const waited = Date.now() - started;
    if (met || waited >= limit) {
      return {
        tab_id: tab.id,
        met,
        waited_ms: waited,
        url: url.slice(0, MAX_TAB_FIELD_CHARS),
        new_tab_id: popup?.tab.id,
        ...(downloads?.length ? { downloads } : {}),
      };
    }
    await sleep(WAIT_POLL_MS);
  }
}

// For a helper, a read is checked before it starts and again before its result leaves.
async function whileLent(msg, read) {
  await assertLent(msg);
  const out = await read();
  await assertLent(msg);
  return out;
}

async function runCommand(msg) {
  assertAllowed(msg);
  switch (msg.op) {
    case "tabs":
      return await listTabsSummary();
    case "focus": {
      const tab = await targetTab(msg.tab_id);
      await chrome.tabs.update(tab.id, { active: true });
      await chrome.windows?.update(tab.windowId, { focused: true });
      return { tab_id: tab.id };
    }
    case "open": {
      if (!/^https?:\/\//i.test(msg.url || "")) {
        throw new CmdError("invalid_url", "only http(s) addresses can be opened");
      }
      const tab = await chrome.tabs.create({ url: msg.url, active: false });
      await groupTab(tab.id, msg.group);
      // A page that is slow, or never answers, is still an opened tab.
      await arrivedTab(tab.id).catch(() => {});
      return { tab_id: tab.id, url: msg.url };
    }
    case "close": {
      const tab = await targetTab(msg.tab_id);
      await chrome.tabs.remove(tab.id);
      return { tab_id: tab.id };
    }
    case "look":
    case "changes":
      return await whileLent(msg, () => readPage(msg.op, msg));
    case "act":
    case "act_batch":
      return await actCommand(msg);
    case "wait":
      return await waitFor(msg);
    case "describe":
      return await describeControls(msg);
    case "login_form":
      return await loginForm(msg);
    case "clear_filled":
      return await clearFilled(msg);
    case "screenshot":
      return await whileLent(msg, () => screenshot(msg));
    case "console_errors":
      return await whileLent(msg, () => consoleErrors(msg));
    case "network_errors":
      return await whileLent(msg, () => networkErrors(msg));
    default:
      throw new CmdError("unknown_op", `unknown op: ${msg.op}`);
  }
}

async function handleCommand(msg) {
  const id = msg.id ?? null;
  if (await isPaused()) {
    await replyCmd(id, false, {
      error: { code: "paused", message: "The owner paused the Agent HQ extension." },
    });
    return;
  }
  try {
    const result = await runCommand(msg);
    // Pausing while a read was in flight must not still hand its answer to the host.
    if (await isPaused()) {
      throw new CmdError("paused", "The owner paused the Agent HQ extension.");
    }
    await replyCmd(id, true, { result });
    await noteLastCommand(msg.op, true, null);
  } catch (err) {
    const code = err.code ?? "command_failed";
    await replyCmd(id, false, { error: { code, message: String(err?.message ?? err) } });
    await noteLastCommand(msg.op, false, code);
  }
}

async function handleNativeMessage(msg) {
  if (!msg || typeof msg !== "object") {
    return;
  }
  if (msg.type === "cmd") {
    await handleCommand(msg);
    return;
  }
  if ((msg.type === "list_tabs" || msg.type === "cdp_probe") && (await isPaused())) {
    return;
  }

  switch (msg.type) {
    case "hello_ack":
      // What Chrome calls this profile, as the host read it. The popup shows it until the owner
      // types a name of their own.
      await chrome.storage.local.set({ chrome_profile: msg.chrome_profile ?? null });
      await setReconnectAttempt(0);
      await reloadIfStale(msg.expected_version);
      await meetFlush();
      break;
    case "meet_ack":
      await meetAck(msg);
      break;
    case "ping": {
      const { profile_id } = await getProfileIdentity();
      sendNative({
        type: "pong",
        id: msg.id ?? null,
        profile_id,
        ts: Date.now(),
      });
      break;
    }
    case "pong":
      await setReconnectAttempt(0);
      break;
    case "list_tabs": {
      const { profile_id } = await getProfileIdentity();
      const summary = await listTabsSummary();
      sendNative({
        type: "tabs",
        id: msg.id ?? null,
        profile_id,
        ...summary,
      });
      break;
    }
    case "cdp_probe":
      await handleCdpProbe(msg);
      break;
    default:
      console.warn("[hq-bridge] unknown message type:", msg.type);
      break;
  }
}

async function scheduleReconnect() {
  if (reconnectTimer !== null || (await isPaused())) {
    return;
  }
  const attempt = await getReconnectAttempt();
  const baseDelay = Math.min(BACKOFF_MAX_MS, BACKOFF_BASE_MS * 2 ** Math.min(attempt, 6));
  const jitter = Math.floor(Math.random() * Math.min(500, baseDelay * 0.25));
  const delayMs = baseDelay + jitter;
  await setReconnectAttempt(attempt + 1);

  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    void connectNative();
  }, delayMs);

  // Fallback alarm in case the service worker suspends before setTimeout fires.
  await chrome.alarms.create(RECONNECT_ALARM, {
    when: Date.now() + Math.max(delayMs, 30000),
  });
}

// Concurrent callers (boot, onInstalled, onStartup, alarms) share one in-flight attempt,
// so only one native port is ever opened.
function connectNative() {
  if (nativePort) {
    return Promise.resolve();
  }
  if (!connectPromise) {
    connectPromise = doConnectNative().finally(() => {
      connectPromise = null;
    });
  }
  return connectPromise;
}

async function doConnectNative() {
  if (reconnectTimer !== null) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
  await chrome.alarms.clear(RECONNECT_ALARM);
  if (nativePort || (await isPaused())) {
    return;
  }

  let port;
  try {
    port = globalThis.hqLink ? await hqLink.open() : chrome.runtime.connectNative(NATIVE_HOST);
  } catch (err) {
    console.warn("[hq-bridge] connectNative failed:", err);
    await scheduleReconnect();
    return;
  }

  // The paired link takes a moment to open, and Pause may have come meanwhile.
  if (await isPaused()) {
    port.disconnect();
    return;
  }
  nativePort = port;
  void paintIcon();

  port.onMessage.addListener((msg) => {
    void handleNativeMessage(msg);
  });

  port.onDisconnect.addListener(() => {
    const err = chrome.runtime.lastError?.message ?? "disconnected";
    console.warn("[hq-bridge] native port disconnected:", err);
    if (nativePort === port) {
      nativePort = null;
    }
    void paintIcon();
    void scheduleReconnect();
  });

  await sendHello();
}

chrome.tabs.onCreated.addListener((tab) => {
  createdTabs.push({ seq: ++createdSeq, at: Date.now(), tab });
  if (createdTabs.length > MAX_CREATED_TABS) createdTabs.shift();
});

chrome.debugger?.onDetach.addListener((source, reason) => {
  if (source.tabId !== undefined) {
    attachedTabs.delete(source.tabId);
  }
  console.warn("[hq-bridge] debugger detached:", source.tabId, reason);
});

async function ensureKeepAliveAlarm() {
  const existing = await chrome.alarms.get(KEEPALIVE_ALARM);
  if (!existing || existing.periodInMinutes !== KEEPALIVE_PERIOD_MINUTES) {
    await chrome.alarms.create(KEEPALIVE_ALARM, {
      periodInMinutes: KEEPALIVE_PERIOD_MINUTES,
    });
  }
}

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === KEEPALIVE_ALARM) {
    void (async () => {
      if (!nativePort) {
        await connectNative();
        return;
      }
      const { profile_id } = await getProfileIdentity();
      sendNative({
        type: "ping",
        id: `ka-${Date.now()}`,
        profile_id,
        ts: Date.now(),
      });
    })();
  } else if (alarm.name === RECONNECT_ALARM) {
    void connectNative();
  }
});

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (sender.id !== chrome.runtime.id) {
    return false;
  }
  if (msg?.hq_page_event && sender.tab) {
    notePageEvent(sender.tab.id, sender.url, msg.hq_page_event);
    return false;
  }
  if (msg?.hq_meet === "lines" && sender.tab) {
    void meetLines(msg, sender).then(sendResponse);
    return true;
  }
  if (msg?.hq_meet === "loaded" && sender.tab) {
    void meetLoaded(msg, sender).then(sendResponse);
    return true;
  }
  // The popup is the only page of ours that asks. A content script has a tab. Firefox can give the
  // popup one too, so then it is told by its address, which a content script's never is.
  if (!msg?.hq_popup || (sender.tab && sender.url !== chrome.runtime.getURL("popup.html"))) {
    return false;
  }
  void (async () => {
    if (msg.hq_popup === "toggle") {
      await setPaused(!(await isPaused()));
    } else if (msg.hq_popup === "pair" && globalThis.hqLink) {
      if (await hqLink.pair(msg.code)) {
        nativePort?.disconnect();
        nativePort = null;
        await setReconnectAttempt(0);
        await connectNative();
      }
    } else if (msg.hq_popup === "rename") {
      await renameProfile(msg.label);
    } else if (msg.hq_popup === "meet_start") {
      await meetStart();
    } else if (msg.hq_popup === "meet_stop") {
      await meetStop();
    }
    sendResponse(await popupState());
  })();
  return true;
});

chrome.runtime.onInstalled.addListener(() => {
  void (async () => {
    await ensureKeepAliveAlarm();
    await connectNative();
    await meetRevive();
  })();
});

chrome.runtime.onStartup.addListener(() => {
  void (async () => {
    await ensureKeepAliveAlarm();
    await connectNative();
    await meetSweep();
  })();
});

// Boot on initial service worker evaluation.
void (async () => {
  await ensureKeepAliveAlarm();
  await connectNative();
  await paintIcon();
})();
