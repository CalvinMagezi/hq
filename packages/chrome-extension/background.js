// Agent HQ Browser Bridge (MV3 Service Worker)
//
// Host to extension: {type:"cmd", id, op, ...params}, op = tabs | focus | open | close | look | changes.
// Extension to host: {type:"cmd_result", id, profile_id, ok:true, result} or
//                    {type:"cmd_result", id, profile_id, ok:false, error:{code, message}}.
// The popup's Pause switch is persisted in storage and checked before every command and every
// reconnect, so a paused profile neither answers nor reconnects until the owner resumes it.
// Deterministic extension ID derived from manifest.json "key":
//   chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/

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
const FRAME_TIMEOUT_MS = 5000;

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
  "https://chrome.google.com/webstore",
  "https://chromewebstore.google.com/",
];

let nativePort = null;
let connectPromise = null;
let reconnectTimer = null;
const attachedTabs = new Set();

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

async function isPaused() {
  const { paused = false } = await chrome.storage.local.get("paused");
  return paused;
}

async function setPaused(paused) {
  await chrome.storage.local.set({ paused });
  if (paused) {
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    await chrome.alarms.clear(RECONNECT_ALARM);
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
  const { profile_label } = await getProfileIdentity();
  const { last_command = null } = await chrome.storage.session.get("last_command");
  return {
    paused: await isPaused(),
    connected: nativePort !== null,
    profile_label,
    last_command,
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
  if (!expected || expected === chrome.runtime.getManifest().version) return;
  const { reloaded_for } = await chrome.storage.local.get("reloaded_for");
  if (reloaded_for === expected) return;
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
    const [active] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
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

function withTimeout(promise, ms) {
  return Promise.race([
    promise,
    new Promise((_, reject) => setTimeout(() => reject(new Error("frame timed out")), ms)),
  ]);
}

// Tabs open before the extension was installed have no content script yet.
async function ensureReader(tabId) {
  try {
    await withTimeout(chrome.tabs.sendMessage(tabId, { hq: "hello" }, { frameId: 0 }), 1000);
    return;
  } catch (_) {
    // fall through to injection
  }
  await chrome.scripting.executeScript({
    target: { tabId, allFrames: true },
    files: ["content.js"],
  });
}

async function readFrame(tabId, frameId, kind, msg, budget) {
  const request = {
    hq: kind,
    prefix: frameId === 0 ? "" : `f${frameId}:`,
    scope: msg.scope,
    query: msg.query,
    max_chars: budget,
  };
  try {
    return await withTimeout(chrome.tabs.sendMessage(tabId, request, { frameId }), FRAME_TIMEOUT_MS);
  } catch (_) {
    return null;
  }
}

function frameBlock(frameId, snap, kind) {
  const head = frameId === 0 ? `page ${snap.url} "${snap.title}"` : `frame f${frameId} ${snap.url}`;
  if (kind === "look" || snap.first) {
    return [head, ...snap.lines];
  }
  const changed = [...snap.added.map((l) => `+ ${l}`), ...snap.removed.map((l) => `- ${l}`)];
  return changed.length ? [head, ...changed] : [];
}

async function readPage(kind, msg) {
  const tab = await targetTab(msg.tab_id);
  if (!pageUrlOk(tab.url)) {
    throw new CmdError("restricted_tab", `Cannot read this kind of page: ${tab.url}`);
  }
  const budget = Math.min(Number(msg.max_chars) || DEFAULT_PAGE_CHARS, MAX_PAGE_CHARS);
  await ensureReader(tab.id);
  const frames = (await chrome.webNavigation.getAllFrames({ tabId: tab.id })) ?? [];
  const ids = frames.map((f) => f.frameId).sort((a, b) => a - b);
  const out = [];
  let used = 0;
  let found = false;
  let truncated = false;
  for (const frameId of ids) {
    const snap = await readFrame(tab.id, frameId, kind, msg, Math.max(budget - used, 0));
    if (!snap?.found) {
      continue;
    }
    found = true;
    truncated = truncated || snap.truncated;
    const block = frameBlock(frameId, snap, kind);
    used += block.join("\n").length + 1;
    out.push(...block);
    if (used >= budget) {
      truncated = true;
      break;
    }
  }
  if (!found && msg.scope) {
    throw new CmdError("scope_not_found", `No ${msg.scope} found on this page`);
  }
  const text = out.join("\n").slice(0, budget);
  return { tab_id: tab.id, text, truncated: truncated || out.join("\n").length > budget };
}

async function runCommand(msg) {
  switch (msg.op) {
    case "tabs":
      return await listTabsSummary();
    case "focus": {
      const tab = await targetTab(msg.tab_id);
      await chrome.tabs.update(tab.id, { active: true });
      await chrome.windows.update(tab.windowId, { focused: true });
      return { tab_id: tab.id };
    }
    case "open": {
      if (!/^https?:\/\//i.test(msg.url || "")) {
        throw new CmdError("invalid_url", "only http(s) addresses can be opened");
      }
      const tab = await chrome.tabs.create({ url: msg.url, active: false });
      return { tab_id: tab.id, url: msg.url };
    }
    case "close": {
      const tab = await targetTab(msg.tab_id);
      await chrome.tabs.remove(tab.id);
      return { tab_id: tab.id };
    }
    case "look":
    case "changes":
      return await readPage(msg.op, msg);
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
      await setReconnectAttempt(0);
      await reloadIfStale(msg.expected_version);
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
    port = chrome.runtime.connectNative(NATIVE_HOST);
  } catch (err) {
    console.warn("[hq-bridge] connectNative failed:", err);
    await scheduleReconnect();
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

chrome.debugger.onDetach.addListener((source, reason) => {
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
  if (sender.id !== chrome.runtime.id || !msg?.hq_popup) {
    return false;
  }
  void (async () => {
    if (msg.hq_popup === "toggle") {
      await setPaused(!(await isPaused()));
    }
    sendResponse(await popupState());
  })();
  return true;
});

chrome.runtime.onInstalled.addListener(() => {
  void (async () => {
    await ensureKeepAliveAlarm();
    await connectNative();
  })();
});

chrome.runtime.onStartup.addListener(() => {
  void (async () => {
    await ensureKeepAliveAlarm();
    await connectNative();
  })();
});

// Boot on initial service worker evaluation.
void (async () => {
  await ensureKeepAliveAlarm();
  await connectNative();
  await paintIcon();
})();
