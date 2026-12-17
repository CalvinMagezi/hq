// Agent HQ Browser Bridge — Slice 0 Spike (MV3 Service Worker)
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

async function sendHello() {
  const { profile_id, profile_label } = await getProfileIdentity();
  const summary = await listTabsSummary();
  sendNative({
    type: "hello",
    profile_id,
    profile_label,
    extension_id: chrome.runtime.id,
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

async function handleNativeMessage(msg) {
  if (!msg || typeof msg !== "object") {
    return;
  }

  switch (msg.type) {
    case "hello_ack":
      await setReconnectAttempt(0);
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
  if (reconnectTimer !== null) {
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
  if (nativePort) {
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

  port.onMessage.addListener((msg) => {
    void handleNativeMessage(msg);
  });

  port.onDisconnect.addListener(() => {
    const err = chrome.runtime.lastError?.message ?? "disconnected";
    console.warn("[hq-bridge] native port disconnected:", err);
    if (nativePort === port) {
      nativePort = null;
    }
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
})();
