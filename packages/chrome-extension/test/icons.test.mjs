// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const dir = new URL("../", import.meta.url);
const manifest = JSON.parse(fs.readFileSync(new URL("manifest.json", dir), "utf8"));
const STATES = ["connected", "paused", "disconnected"];
const SIZES = [16, 32, 48, 128];

function pngSize(file) {
  const b = fs.readFileSync(new URL(file, dir));
  assert.equal(b.subarray(0, 8).toString("hex"), "89504e470d0a1a0a", `${file} is not a PNG`);
  return [b.readUInt32BE(16), b.readUInt32BE(20)];
}

test("every state has every size, and each file is a PNG of that size", () => {
  for (const state of STATES) {
    for (const n of SIZES) {
      assert.deepEqual(pngSize(`icons/${state}-${n}.png`), [n, n], `${state}-${n}`);
    }
  }
});

test("the manifest points at icons that exist", () => {
  const refs = [...Object.values(manifest.icons), ...Object.values(manifest.action.default_icon)];
  assert.equal(refs.length, 2 * SIZES.length);
  for (const ref of refs) assert.ok(fs.existsSync(new URL(ref, dir)), ref);
  // Before the worker has run there is no connection, so the toolbar starts on the quiet state.
  assert.equal(manifest.action.default_icon["16"], "icons/disconnected-16.png");
});
