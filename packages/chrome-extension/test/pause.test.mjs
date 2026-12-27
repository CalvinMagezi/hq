// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import { runWorker } from "./worker.mjs";

function boot() {
  const store = {};
  const ports = [];
  const sent = [];
  const listeners = {};
  const queries = { count: 0 };
  const reloads = { count: 0 };
  const icons = [];
  const area = {
    async get(keys) {
      const list = Array.isArray(keys) ? keys : [keys];
      return Object.fromEntries(list.filter((k) => k in store).map((k) => [k, store[k]]));
    },
    async set(obj) {
      Object.assign(store, obj);
    },
  };
  const event = (name) => ({ addListener: (fn) => (listeners[name] = fn) });
  const chrome = {
    storage: { local: area, session: area },
    alarms: {
      get: async () => null,
      create: async () => {},
      clear: async () => {},
      onAlarm: event("alarm"),
    },
    runtime: {
      id: "ext",
      getManifest: () => ({ version: "0.3.0" }),
      reload: () => { reloads.count += 1; },
      connectNative() {
        const port = {
          disconnected: false,
          onMessage: { addListener: (fn) => (port.deliver = fn) },
          onDisconnect: { addListener: (fn) => (port.fireDisconnect = fn) },
          postMessage: (m) => sent.push(m),
          disconnect: () => (port.disconnected = true),
        };
        ports.push(port);
        return port;
      },
      onMessage: event("popup"),
      onInstalled: event("installed"),
      onStartup: event("startup"),
    },
    action: { setIcon: async ({ path }) => { icons.push(path[16]); } },
    debugger: { onDetach: event("detach") },
    tabs: { query: async () => { queries.count += 1; return []; }, onCreated: event("created") },
  };
  runWorker({ chrome, console, setTimeout, clearTimeout, crypto, TextEncoder });
  const popup = (msg) =>
    new Promise((resolve) => listeners.popup(msg, { id: "ext" }, resolve));
  return { ports, sent, popup, queries, reloads, icons };
}

const settle = () => new Promise((r) => setTimeout(r, 20));
const results = (sent) => sent.filter((m) => m.type === "cmd_result");

test("pausing refuses host commands until resumed", async () => {
  const { ports, sent, popup, queries, icons } = boot();
  await settle();
  assert.equal(ports.length, 1);
  const first = ports[0];
  assert.equal(icons.at(-1), "icons/connected-16.png");

  first.deliver({ type: "cmd", id: "a", op: "tabs" });
  await settle();
  assert.equal(results(sent).at(-1).ok, true);

  const state = await popup({ hq_popup: "toggle" });
  assert.equal(state.paused, true);
  assert.equal(first.disconnected, true);
  assert.equal(icons.at(-1), "icons/paused-16.png");

  // A command that still arrives on the old port is not run and nothing is answered (the port is
  // gone, so the host sees the profile drop out rather than a result).
  const before = { results: results(sent).length, queries: queries.count };
  first.deliver({ type: "cmd", id: "b", op: "tabs" });
  await settle();
  assert.equal(results(sent).length, before.results);
  assert.equal(queries.count, before.queries);

  const resumed = await popup({ hq_popup: "toggle" });
  assert.equal(resumed.paused, false);
  await settle();
  assert.equal(ports.length, 2);
  assert.equal(icons.at(-1), "icons/connected-16.png");
  ports[1].deliver({ type: "cmd", id: "c", op: "tabs" });
  await settle();
  assert.equal(results(sent).at(-1).ok, true);
});

test("the popup reports the last command by name and outcome only", async () => {
  const { ports, popup } = boot();
  await settle();
  assert.equal((await popup({ hq_popup: "status" })).last_command, null);
  ports[0].deliver({ type: "cmd", id: "a", op: "tabs" });
  await settle();
  let state = await popup({ hq_popup: "status" });
  assert.equal(state.last_command.op, "tabs");
  assert.equal(state.last_command.ok, true);
  assert.deepEqual(Object.keys(state.last_command).sort(), ["at", "code", "ok", "op"]);
  ports[0].deliver({ type: "cmd", id: "b", op: "nope" });
  await settle();
  state = await popup({ hq_popup: "status" });
  assert.equal(state.last_command.ok, false);
  assert.equal(state.last_command.code, "unknown_op");
  assert.equal(state.version, "0.3.0");
});

test("a host expecting another version reloads the extension once", async () => {
  const { ports, reloads } = boot();
  await settle();
  ports[0].deliver({ type: "hello_ack", ok: true, expected_version: "0.3.0" });
  await settle();
  assert.equal(reloads.count, 0);
  ports[0].deliver({ type: "hello_ack", ok: true, expected_version: "0.4.0" });
  await settle();
  assert.equal(reloads.count, 1);
  ports[0].deliver({ type: "hello_ack", ok: true, expected_version: "0.4.0" });
  await settle();
  assert.equal(reloads.count, 1);
});

test("a profile the owner names is told to the host under that name", async () => {
  const { sent, popup } = boot();
  await settle();
  const hellos = () => sent.filter((m) => m.type === "hello");
  const made = hellos()[0].profile_label;
  const state = await popup({ hq_popup: "rename", label: "  Work\n" });
  assert.equal(state.profile_label, "Work");
  await settle();
  assert.equal(hellos().at(-1).profile_label, "Work");
  assert.equal(hellos().at(-1).profile_id, hellos()[0].profile_id);
  // Cleared, it goes back to the made-up name.
  assert.equal((await popup({ hq_popup: "rename", label: "" })).profile_label, made);
});

test("the icon shows not connected when the host drops the port", async () => {
  const { ports, icons } = boot();
  await settle();
  assert.equal(icons.at(-1), "icons/connected-16.png");
  ports[0].fireDisconnect();
  await settle();
  assert.equal(icons.at(-1), "icons/disconnected-16.png");
});
