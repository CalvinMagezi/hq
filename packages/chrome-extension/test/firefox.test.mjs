// The Firefox build: its link to the host and what goes into its package.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHmac, webcrypto } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const CODE = "ab".repeat(32);
const proof = (code, side, mine, theirs) => createHmac("sha256", code).update(`${side}:${mine}:${theirs}`).digest("hex");

// link.js in a context whose socket is answered by `host`, which holds `hostCode`.
function link(hostCode) {
  const store = {};
  const sent = [];
  class Socket {
    static OPEN = 1;
    readyState = 1;
    constructor(url) {
      this.url = url;
      setImmediate(() => this.onopen?.());
    }
    send(text) {
      const msg = JSON.parse(text);
      sent.push(msg);
      const answer = (reply) => setImmediate(() => this.onmessage?.({ data: JSON.stringify(reply) }));
      if (msg.type === "auth_hello") {
        this.mine = msg.nonce;
        answer({ type: "auth_challenge", nonce: "server-nonce", proof: proof(hostCode, "hq-server", msg.nonce, "server-nonce") });
      } else if (msg.type === "auth_proof") {
        if (msg.proof === proof(hostCode, "hq-browser", this.mine, "server-nonce")) answer({ type: "auth_ok" });
        else setImmediate(() => this.onclose?.());
      }
    }
    close() {}
  }
  const context = vm.createContext({
    chrome: {
      storage: { local: { get: async (k) => ({ [k]: store[k] }), set: async (v) => Object.assign(store, v) } },
      runtime: { getPlatformInfo: async () => ({}) },
    },
    crypto: webcrypto,
    TextEncoder,
    Uint8Array,
    WebSocket: Socket,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
  });
  vm.runInContext(fs.readFileSync(new URL("../firefox/link.js", import.meta.url), "utf8"), context);
  return { hq: context.hqLink, sent };
}

test("a paired link opens, and the code itself never travels", async () => {
  const { hq, sent } = link(CODE);
  assert.equal(await hq.paired(), false);
  assert.equal(await hq.pair(`  ${CODE.toUpperCase()}\n`), true);
  const port = await hq.open();
  port.postMessage({ type: "hello" });
  assert.deepEqual(sent.map((m) => m.type), ["auth_hello", "auth_proof", "hello"]);
  assert.ok(!JSON.stringify(sent).includes(CODE));
  port.disconnect();
});

test("whatever answers without the code is told nothing", async () => {
  const { hq, sent } = link("cd".repeat(32));
  await hq.pair(CODE);
  await assert.rejects(hq.open(), /does not hold the pairing code/);
  assert.deepEqual(sent.map((m) => m.type), ["auth_hello"]);
});

test("only a whole code is kept", async () => {
  const { hq } = link(CODE);
  assert.equal(await hq.pair("abc"), false);
  assert.equal(await hq.paired(), false);
  await assert.rejects(hq.open(), /not paired/);
});

test("the package asks for nothing Firefox lacks and holds every file it names", () => {
  const out = fs.mkdtempSync(path.join(os.tmpdir(), "hq-firefox-"));
  const tool = fileURLToPath(new URL("../tools/build-firefox.py", import.meta.url));
  const zip = execFileSync("python3", [tool, out], { encoding: "utf8" }).trim();
  const read = "import json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); print(json.dumps([z.namelist(), json.loads(z.read('manifest.json'))]))";
  const [names, manifest] = JSON.parse(execFileSync("python3", ["-I", "-c", read, zip], { encoding: "utf8" }));
  fs.rmSync(out, { recursive: true, force: true });
  for (const no of ["debugger", "nativeMessaging", "tabGroups", "downloads"]) assert.ok(!manifest.permissions.includes(no), no);
  assert.ok(!("key" in manifest));
  assert.ok(!manifest.content_security_policy.extension_pages.includes("upgrade-insecure-requests"));
  const named = [...manifest.background.scripts, ...manifest.content_scripts.flatMap((c) => c.js), manifest.action.default_popup];
  for (const file of named) assert.ok(names.includes(file), file);
});
