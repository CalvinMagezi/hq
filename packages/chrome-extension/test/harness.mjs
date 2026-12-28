// A fake `chrome` for the service worker: scripted frames, a recording debugger, native messages.
import { runWorker } from "./worker.mjs";

const clone = (v) => JSON.parse(JSON.stringify(v ?? null));
export const settle = (ms = 20) => new Promise((r) => setTimeout(r, ms));

export function boot({ tab, frames, onFrame, onCdp, attachError, downloads } = {}) {
  const state = {
    tab: { id: 7, windowId: 1, active: true, url: "https://example.com/a", ...tab },
    frames: frames ?? [{ frameId: 0, parentFrameId: -1, url: "https://example.com/a" }],
  };
  const store = {};
  const sent = [];
  const frameCalls = [];
  const cdpCalls = [];
  const log = { attach: 0, detach: 0 };
  const listeners = {};
  const debuggerListeners = new Set();
  const area = {
    async get(keys) {
      const list = Array.isArray(keys) ? keys : [keys];
      return Object.fromEntries(list.filter((k) => k in store).map((k) => [k, store[k]]));
    },
    async set(obj) {
      Object.assign(store, clone(obj));
    },
    async remove(key) {
      delete store[key];
    },
  };
  const event = (name) => ({ addListener: (fn) => (listeners[name] = fn) });
  let deliver;
  const chrome = {
    ...(downloads ? { downloads } : {}),
    storage: { local: area, session: area },
    alarms: { get: async () => null, create: async () => {}, clear: async () => {}, onAlarm: event("alarm") },
    runtime: {
      getManifest: () => ({ version: "0.4.0" }),
      reload() {},
      id: "ext",
      connectNative() {
        return {
          onMessage: { addListener: (fn) => (deliver = fn) },
          onDisconnect: { addListener() {} },
          postMessage: (m) => sent.push(JSON.parse(JSON.stringify(m))),
          disconnect() {},
        };
      },
      onMessage: event("popup"),
      onInstalled: event("installed"),
      onStartup: event("startup"),
    },
    tabs: {
      query: async () => [{ ...state.tab }],
      get: async () => ({ ...state.tab }),
      goBack: async () => {
        if (state.noHistory) throw new Error("Cannot find a next page in history.");
        state.went = "back";
      },
      onCreated: event("created"),
      onRemoved: event("removed"),
      onUpdated: event("updated"),
      sendMessage: async (_tabId, req, { frameId }) => {
        frameCalls.push(clone({ frameId, ...req }));
        if (req.hq === "hello") return { ok: true };
        if (req.hq === "origin" && frameId === 0) {
          const origin = state.docOrigin ?? new URL(state.tab.url).origin;
          return { ok: true, origin, ...(state.hqApp ? { hq_app: true } : {}) };
        }
        return onFrame ? onFrame(req, frameId, state) : { ok: true };
      },
    },
    scripting: { executeScript: async () => {} },
    webNavigation: { getAllFrames: async () => state.frames },
    debugger: {
      onDetach: event("detach"),
      onEvent: {
        addListener: (fn) => debuggerListeners.add(fn),
        removeListener: (fn) => debuggerListeners.delete(fn),
      },
      attach: async () => {
        if (attachError) throw new Error(attachError);
        log.attach += 1;
      },
      detach: async () => {
        log.detach += 1;
      },
      sendCommand: async (_target, method, params) => {
        cdpCalls.push(clone({ method, params }));
        return onCdp ? await onCdp(method, params, { emit }) : {};
      },
    },
  };
  const emit = (method, params) => debuggerListeners.forEach((fn) => fn({ tabId: state.tab.id }, method, params));
  runWorker({ chrome, console, setTimeout, clearTimeout, crypto, TextEncoder, URL });
  const created = (tab) => listeners.created(tab);

  async function run(msg, wait = 400) {
    await settle();
    sent.length = 0;
    // The host always names the approved origin on an act; a test that says nothing gets the tab's own.
    const act = msg.op === "act" || msg.op === "act_batch";
    const origin = act && !("expect_origin" in msg) ? { expect_origin: new URL(state.tab.url).origin } : {};
    deliver({ type: "cmd", id: "c1", ...origin, ...msg });
    for (let waited = 0; waited < wait && !sent.some((m) => m.type === "cmd_result"); waited += 10) {
      await settle(10);
    }
    return sent.find((m) => m.type === "cmd_result");
  }
  return { run, chrome, sent, frameCalls, cdpCalls, log, state, store, listeners, deliver: (m) => deliver(m), created, emit };
}
