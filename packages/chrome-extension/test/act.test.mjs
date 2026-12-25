// Run: node --test packages/chrome-extension/test
import test from "node:test";
import assert from "node:assert/strict";
import { boot, settle } from "./harness.mjs";

const diffReply = { ok: true, added: ['[e4] button "Done"'], removed: [], dialogs: ["Saved"], more: 0 };
const click = { kind: "click", ref: "e3" };
const mouseTypes = (cdpCalls) =>
  cdpCalls.filter((c) => c.method === "Input.dispatchMouseEvent").map((c) => c.params.type);

function frames(handlers = {}) {
  return (req) => (handlers[req.hq] ?? ((r) => (r.hq === "act_end" ? diffReply : { ok: true })))(req);
}

test("Tier A act uses no debugger and reports url, dialogs, new tabs and changed controls", async () => {
  let ext;
  ext = boot({
    onFrame: frames({
      act: () => {
        ext.state.tab.url = "https://example.com/b";
        ext.created({ id: 9, openerTabId: 7, pendingUrl: "https://example.com/popup" });
        ext.created({ id: 10, openerTabId: 99, pendingUrl: "https://elsewhere.test/" });
        return { ok: true };
      },
    }),
  });
  const res = await ext.run({ op: "act", step: click });
  assert.equal(res.ok, true);
  assert.equal(ext.log.attach, 0, "no infobar for a plain step");
  assert.equal(res.result.steps[0].tier, "A");
  assert.deepEqual(res.result.diff.url, { from: "https://example.com/a", to: "https://example.com/b" });
  assert.deepEqual(res.result.diff.dialogs, ["Saved"]);
  assert.deepEqual(res.result.diff.added, ['[e4] button "Done"']);
  assert.deepEqual(res.result.diff.popups, [{ tab_id: 9, url: "https://example.com/popup" }]);
});

test("a step Tier A cannot do falls back to the debugger and detaches", async () => {
  const ext = boot({
    onFrame: frames({
      act: () => ({ ok: false, code: "not_actionable", retry_trusted: true }),
      locate: () => ({ ok: true, x: 10, y: 20, checked: false }),
    }),
  });
  const res = await ext.run({ op: "act", step: click });
  assert.equal(res.result.ok, true);
  assert.equal(res.result.steps[0].tier, "B");
  assert.deepEqual(mouseTypes(ext.cdpCalls), ["mouseMoved", "mousePressed", "mouseReleased"]);
  assert.equal(ext.log.attach, 1);
  assert.equal(ext.log.detach, 1);
});

test("the debugger is detached when a trusted step throws, and the tab is usable again", async () => {
  const ext = boot({
    onFrame: frames({ locate: () => ({ ok: true, x: 1, y: 1 }) }),
    onCdp: (method, params) => {
      if (params?.type === "mousePressed") throw new Error("target closed");
      return {};
    },
  });
  const failed = await ext.run({ op: "act", step: { ...click, trusted: true } });
  assert.equal(failed.result.ok, false);
  assert.match(failed.result.error.message, /target closed/);
  assert.equal(ext.log.detach, 1);
  const again = await ext.run({ op: "act", step: { ...click, trusted: true } });
  assert.equal(ext.log.attach, 2, "the tab was not left marked busy");
  assert.equal(again.result.ok, false);
});

test("trusted goes straight to the debugger without a page step", async () => {
  const ext = boot({ onFrame: frames({ locate: () => ({ ok: true, x: 5, y: 6 }) }) });
  await ext.run({ op: "act", step: { ...click, trusted: true } });
  assert.equal(ext.frameCalls.some((c) => c.hq === "act"), false);
  assert.equal(ext.log.attach, 1);
});

test("a trusted Enter is checked by the page first and never dispatched when it needs approval", async () => {
  const keyEvents = (ext) => ext.cdpCalls.filter((c) => c.method === "Input.dispatchKeyEvent");
  const blocked = boot({
    onFrame: frames({
      act: (r) =>
        r.step.dry
          ? { ok: false, code: "approval_required", message: 'form whose submit control is named "Pay now" needs the owner\'s approval' }
          : { ok: true },
    }),
  });
  const res = await blocked.run({ op: "act", step: { kind: "press", ref: "e1", key: "Enter", trusted: true } });
  assert.equal(res.error?.code ?? res.result?.error?.code, "approval_required");
  assert.equal(keyEvents(blocked).length, 0, "no real keystroke");
  assert.equal(blocked.log.detach, blocked.log.attach);

  const allowed = boot({ onFrame: frames() });
  await allowed.run({ op: "act", step: { kind: "press", ref: "e1", key: "Enter", trusted: true, sensitive: true } });
  assert.equal(keyEvents(allowed).length, 2);
});

test("a cross-origin iframe target is aimed at the frame's place in the page", async () => {
  const ext = boot({
    frames: [
      { frameId: 0, parentFrameId: -1, url: "https://example.com/a" },
      { frameId: 2, parentFrameId: 0, url: "https://pay.example.net/f" },
    ],
    onFrame: frames({
      locate: () => ({ ok: true, x: 10, y: 20, checked: false }),
      iframe_rect: () => ({ ok: true, x: 100, y: 50 }),
    }),
  });
  const res = await ext.run({ op: "act", step: { kind: "click", ref: "f2:e1" } });
  assert.equal(res.result.steps[0].tier, "B");
  const press = ext.cdpCalls.find((c) => c.params?.type === "mousePressed");
  assert.deepEqual([press.params.x, press.params.y], [110, 70]);
  assert.equal(ext.frameCalls.find((c) => c.hq === "locate").frameId, 2);
});

// The debugger lists each frame's worlds; only this extension's isolated one holding the token
// answers with the input.
const worlds = (answer) => (method, params, { emit }) => {
  if (method === "Runtime.enable") {
    emit("Runtime.executionContextCreated", { context: { id: 1, origin: "https://example.com", auxData: { type: "default" } } });
    emit("Runtime.executionContextCreated", { context: { id: 2, origin: "chrome-extension://other", auxData: { type: "isolated" } } });
    emit("Runtime.executionContextCreated", { context: { id: 3, origin: "chrome-extension://ext", auxData: { type: "isolated" } } });
  }
  if (method === "Runtime.evaluate") return { result: answer(params) };
  return {};
};
const setFiles = (ext) => ext.cdpCalls.filter((c) => c.method === "DOM.setFileInputFiles");

test("upload hands the debugger the held input itself, from this extension's own world", async () => {
  const ext = boot({
    onFrame: frames({ hold_upload: () => ({ ok: true }) }),
    onCdp: worlds(() => ({ type: "object", subtype: "node", objectId: "obj-1" })),
  });
  const res = await ext.run({ op: "act", step: { kind: "upload", ref: "e2", files: ["/tmp/a.txt"] } });
  assert.equal(res.result.ok, true, JSON.stringify(res));
  assert.deepEqual(setFiles(ext)[0].params, { files: ["/tmp/a.txt"], objectId: "obj-1" });
  const asked = ext.cdpCalls.filter((c) => c.method === "Runtime.evaluate").map((c) => c.params.contextId);
  assert.deepEqual(asked, [3], "never the page's world or another extension's");
  assert.ok(ext.frameCalls.some((c) => c.hq === "drop_upload"));
  assert.equal(ext.cdpCalls.at(-1).method, "Runtime.disable");
  assert.equal(ext.log.detach, 1);
});

test("an upload whose input is gone sends no files and still cleans up", async () => {
  const gone = boot({
    onFrame: frames({ hold_upload: () => ({ ok: true }) }),
    onCdp: worlds(() => ({ type: "object", subtype: "null" })),
  });
  const res = await gone.run({ op: "act", step: { kind: "upload", ref: "e2", files: ["/tmp/a.txt"] } });
  assert.equal(res.result.error.code, "not_found");
  assert.equal(setFiles(gone).length, 0);
  assert.ok(gone.frameCalls.some((c) => c.hq === "drop_upload"));
});

const signIn = { kind: "fill_secret", ref: "f2:e1", field: "password", value: "canary-9f2Kd", allow_origins: ["https://example.com"] };
const twoFrames = [
  { frameId: 0, parentFrameId: -1, url: "https://example.com/a" },
  { frameId: 2, parentFrameId: 0, url: "https://example.com/login" },
];

test("a saved login goes to the frame's reader alone: no debugger, no page read, no echo", async () => {
  const ext = boot({ frames: twoFrames, onFrame: frames({ secret_fill: () => ({ ok: true }) }) });
  const res = await ext.run({ op: "act", step: signIn });
  assert.equal(res.result.ok, true, JSON.stringify(res));
  const sent = ext.frameCalls.find((c) => c.hq === "secret_fill");
  assert.deepEqual(sent, {
    frameId: 2, hq: "secret_fill", ref: "e1", field: "password", value: "canary-9f2Kd", allow: ["https://example.com"],
  });
  assert.equal(ext.frameCalls.filter((c) => c.value !== undefined).length, 1);
  assert.equal(ext.frameCalls.some((c) => c.hq === "act_begin" || c.hq === "act_end" || c.hq === "act"), false);
  assert.equal(ext.log.attach, 0);
  assert.ok(!JSON.stringify(ext.sent).includes("canary"));
});

test("a refused or unanswered sign-in step says why without the value", async () => {
  for (const [answer, code] of [
    [() => ({ ok: false, code: "form_leaves_site", message: "the form sends elsewhere" }), "form_leaves_site"],
    [() => null, "step_failed"],
  ]) {
    const ext = boot({ frames: twoFrames, onFrame: frames({ secret_fill: answer }) });
    const res = await ext.run({ op: "act", step: signIn });
    assert.equal(res.result.error.code, code);
    assert.ok(!JSON.stringify(ext.sent).includes("canary"));
  }
});

test("a sign-in on a tab that left the approved site never reaches the reader", async () => {
  const ext = boot({ frames: twoFrames, onFrame: frames() });
  const res = await ext.run({ op: "act", step: signIn, expect_origin: "https://other.test" });
  assert.equal(res.error.code, "origin_mismatch");
  assert.equal(ext.frameCalls.some((c) => c.hq === "secret_fill"), false);
});

test("clear_filled reaches every frame, and describe names controls frame by frame", async () => {
  const ext = boot({
    frames: twoFrames,
    onFrame: frames({
      describe: (req) => (req.ref === "e9" ? { ok: false } : { ok: true, role: "textbox", name: "Email" }),
    }),
  });
  const cleared = await ext.run({ op: "clear_filled", tab_id: 7 });
  assert.deepEqual(cleared.result, { tab_id: 7 });
  assert.deepEqual(ext.frameCalls.filter((c) => c.hq === "secret_clear").map((c) => c.frameId).sort(), [0, 2]);
  const described = await ext.run({ op: "describe", tab_id: 7, refs: ["f2:e1", "e9"] });
  assert.deepEqual(described.result.controls, [{ ref: "f2:e1", role: "textbox", name: "Email" }]);
});

test("a control the pointer's hover moves or covers is not pressed", async () => {
  for (const later of [{ x: 10, y: 90 }, { x: 10, y: 20, covered: true }]) {
    let looks = 0;
    const ext = boot({
      onFrame: frames({ locate: () => (++looks === 1 ? { ok: true, x: 10, y: 20 } : { ok: true, ...later }) }),
    });
    const res = await ext.run({ op: "act", step: { ...click, trusted: true } });
    assert.equal(res.result.error.code, "target_covered", JSON.stringify(res));
    assert.deepEqual(mouseTypes(ext.cdpCalls), ["mouseMoved"]);
  }
});

test("act_batch stops at the first failure and says what it skipped", async () => {
  let calls = 0;
  const ext = boot({
    onFrame: frames({
      act: () => (++calls === 2 ? { ok: false, code: "not_found", message: "gone" } : { ok: true }),
    }),
  });
  const res = await ext.run({ op: "act_batch", steps: [click, click, click] }, 3000);
  assert.equal(res.result.ok, false);
  assert.equal(res.result.steps.length, 2);
  assert.equal(res.result.skipped, 1);
  assert.equal(res.result.error.code, "not_found");
});

test("a sensitive control is refused by the page step unless the step says so", async () => {
  const ext = boot({
    onFrame: frames({ act: (r) => (r.step.sensitive ? { ok: true } : { ok: false, code: "approval_required", message: "needs approval" }) }),
  });
  const plain = await ext.run({ op: "act", step: click });
  assert.equal(plain.result.error.code, "approval_required");
  const marked = await ext.run({ op: "act", step: { ...click, sensitive: true } });
  assert.equal(marked.result.ok, true);
});

test("a screenshot is downscaled and split under the native message limit", async () => {
  const image = "A".repeat(1_000_000);
  const ext = boot({
    onCdp: (method) =>
      method === "Page.getLayoutMetrics"
        ? { cssVisualViewport: { pageX: 0, pageY: 0, clientWidth: 1800, clientHeight: 900 } }
        : method === "Page.captureScreenshot"
          ? { data: image }
          : {},
  });
  const res = await ext.run({ op: "screenshot" });
  const chunks = ext.sent.filter((m) => m.type === "cmd_chunk");
  assert.equal(chunks.length, 3);
  assert.ok(chunks.every((c) => JSON.stringify(c).length < 900 * 1024));
  assert.equal(chunks.map((c) => c.data).join(""), image);
  assert.equal(res.result.chunks, 3);
  assert.equal(res.result.data_b64, undefined);
  const shot = ext.cdpCalls.find((c) => c.method === "Page.captureScreenshot").params;
  assert.equal(shot.clip.scale, 0.5);
  assert.equal(res.result.width, 900);
  assert.equal(ext.log.detach, 1);
});

test("a screenshot too big at every size is refused, and still detaches", async () => {
  const ext = boot({
    onCdp: (method) =>
      method === "Page.getLayoutMetrics"
        ? { cssVisualViewport: { pageX: 0, pageY: 0, clientWidth: 800, clientHeight: 600 } }
        : method === "Page.captureScreenshot"
          ? { data: "A".repeat(3 * 1024 * 1024 + 1) }
          : {},
  });
  const res = await ext.run({ op: "screenshot" });
  assert.equal(res.error.code, "image_too_large");
  assert.equal(ext.log.detach, 1);
});

test("Tier 3: cookies and value reads are refused before any page or debugger is touched", async () => {
  const ext = boot();
  const cases = [
    { op: "act", step: { kind: "fill", ref: "e1", text: "x document.cookie" } },
    { op: "act", step: { kind: "get_value", ref: "e1" } },
    { op: "act_batch", steps: [click, { kind: "eval", text: "1" }] },
    { op: "look", query: "Network.getAllCookies" },
    { op: "console_errors", cookies: true },
  ];
  for (const msg of cases) {
    const res = await ext.run(msg);
    assert.equal(res.ok, false, JSON.stringify(msg));
    assert.equal(res.error.code, "blocked", JSON.stringify(msg));
  }
  assert.equal(ext.log.attach, 0);
  assert.equal(ext.frameCalls.filter((c) => c.hq !== "hello").length, 0);
});

test("console_errors lists errors seen while listening and hides cookie talk", async () => {
  const ext = boot({
    onCdp: (method, _p, { emit }) => {
      if (method === "Runtime.enable") {
        setTimeout(() => {
          emit("Runtime.consoleAPICalled", { type: "error", args: [{ value: "boom" }] });
          emit("Runtime.consoleAPICalled", { type: "log", args: [{ value: "fine" }] });
          emit("Runtime.consoleAPICalled", { type: "error", args: [{ value: "sid=1; Cookie leaked" }] });
        }, 5);
      }
      return {};
    },
  });
  const res = await ext.run({ op: "console_errors", wait_ms: 40 });
  assert.deepEqual(
    res.result.errors.map((e) => e.text),
    ["boom", "[hidden: mentions cookies]"],
  );
  assert.equal(ext.log.detach, 1);
});

test("network_errors keeps failing responses without their query strings", async () => {
  const ext = boot({
    onFrame: frames({ resource_errors: () => ({ ok: true, errors: [{ url: "https://example.com/old", status: 404 }] }) }),
    onCdp: (method, _p, { emit }) => {
      if (method === "Network.enable") {
        setTimeout(() => {
          emit("Network.responseReceived", { type: "XHR", response: { url: "https://example.com/api?token=secret", status: 500 } });
          emit("Network.responseReceived", { type: "XHR", response: { url: "https://example.com/ok", status: 200 } });
        }, 5);
      }
      return {};
    },
  });
  const res = await ext.run({ op: "network_errors", wait_ms: 40 });
  assert.deepEqual(res.result.errors, [
    { url: "https://example.com/api", status: 500, type: "XHR" },
    { url: "https://example.com/old", status: 404 },
  ]);
});

test("a tab the debugger cannot attach to is a clear error", async () => {
  const ext = boot({ attachError: "Another debugger is already attached", onFrame: frames({ locate: () => ({ ok: true, x: 1, y: 1 }) }) });
  const res = await ext.run({ op: "act", step: { ...click, trusted: true } });
  assert.equal(res.result.error.code, "debugger_unavailable");
});

test("console text and network paths are stripped of token-shaped values", async () => {
  const jwt = ["eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxMjM0NTY3ODkwIn0", "abc123def456"].join(".");
  const ext = boot({
    onCdp: (method, _p, { emit }) => {
      if (method === "Runtime.enable") {
        setTimeout(() => {
          emit("Runtime.consoleAPICalled", { type: "error", args: [{ value: `auth failed ${jwt}` }] });
          emit("Runtime.consoleAPICalled", { type: "error", args: [{ value: "request failed password=hunter2 for user" }] });
          emit("Runtime.consoleAPICalled", { type: "error", args: [{ value: "key a1B2c3D4e5F6g7H8i9J0k1L2m3N4" }] });
        }, 5);
      }
      if (method === "Network.enable") {
        setTimeout(() => {
          emit("Network.responseReceived", { type: "XHR", response: { url: "https://example.com/reset/9f8e7d6c5b4a39281706f5e4d3c2b1a0/confirm", status: 400 } });
        }, 5);
      }
      return {};
    },
  });
  const consoleRes = await ext.run({ op: "console_errors", wait_ms: 40 });
  const text = consoleRes.result.errors.map((e) => e.text).join("\n");
  assert.ok(!text.includes("eyJ") && !text.includes("hunter2") && !text.includes("a1B2c3D4"), text);
  assert.match(text, /\[redacted\]/);
  const netRes = await ext.run({ op: "network_errors", wait_ms: 40 });
  assert.ok(netRes.result.errors.some((e) => e.url === "https://example.com/reset/[redacted]/confirm"), JSON.stringify(netRes.result));
});

test("a screenshot masks secret fields in every frame and always unmasks", async () => {
  const ext = boot({
    frames: [{ frameId: 0, parentFrameId: -1, url: "https://example.com/" }, { frameId: 4, parentFrameId: 0, url: "https://pay.example.com/" }],
    onCdp: (method) =>
      method === "Page.getLayoutMetrics"
        ? { cssVisualViewport: { pageX: 0, pageY: 0, clientWidth: 800, clientHeight: 600 } }
        : method === "Page.captureScreenshot"
          ? { data: "A".repeat(3 * 1024 * 1024 + 1) }
          : {},
  });
  const res = await ext.run({ op: "screenshot" });
  assert.equal(res.error.code, "image_too_large");
  const hq = ext.frameCalls.map((c) => `${c.hq}@${c.frameId}`).filter((s) => s.startsWith("shot_"));
  assert.deepEqual(hq.sort(), ["shot_mask@0", "shot_mask@4", "shot_unmask@0", "shot_unmask@4"]);
});

test("a screenshot that waits its turn is taken with the secret fields masked", async () => {
  let masked = false;
  const seen = [];
  const ext = boot({
    onFrame: (req) => {
      if (req.hq === "shot_mask") masked = true;
      if (req.hq === "shot_unmask") masked = false;
      return { ok: true };
    },
    onCdp: async (method) => {
      if (method === "Page.getLayoutMetrics") {
        return { cssVisualViewport: { pageX: 0, pageY: 0, clientWidth: 800, clientHeight: 600 } };
      }
      if (method !== "Page.captureScreenshot") return {};
      await settle(60);
      seen.push(masked);
      return { data: "AAAA" };
    },
  });
  await settle();
  ext.deliver({ type: "cmd", id: "one", op: "screenshot" });
  ext.deliver({ type: "cmd", id: "two", op: "screenshot" });
  await settle(500);
  assert.deepEqual(seen, [true, true]);
  assert.equal(masked, false, "the page is left as it was");
});

test("a trusted fill types nothing unless the page confirms the approved control has focus", async () => {
  for (const [label, handlers, code] of [
    ["focus lands elsewhere", { confirm_focus: () => ({ ok: false, code: "focus_mismatch", message: "no" }) }, "focus_mismatch"],
    ["the field turned sensitive", { act: () => ({ ok: false, code: "approval_required", message: "no" }) }, "approval_required"],
    ["the frame is silent", { confirm_focus: () => null }, "focus_mismatch"],
  ]) {
    const ext = boot({ onFrame: frames({ locate: () => ({ ok: true, x: 1, y: 1 }), ...handlers }) });
    const res = await ext.run({ op: "act", step: { kind: "fill", ref: "e3", text: "secret", trusted: true } });
    assert.equal(JSON.stringify(res).includes(`"${code}"`), true, `${label}: ${JSON.stringify(res)}`);
    assert.ok(!ext.cdpCalls.some((c) => c.method === "Input.insertText"), `${label}: text must not be inserted`);
  }
});

test("an act without the approved origin is refused before any frame is touched", async () => {
  const ext = boot({ onFrame: frames() });
  const res = await ext.run({ op: "act", step: click, expect_origin: undefined });
  assert.equal(res.error.code, "invalid_params");
  assert.equal(ext.frameCalls.filter((c) => c.hq === "act").length, 0);
});

test("a step is not dispatched when the tab or its document is on another origin than approved", async () => {
  const elsewhere = boot({ onFrame: frames() });
  const a = await elsewhere.run({ op: "act", step: click, expect_origin: "https://other.test" });
  assert.equal(a.error.code, "origin_mismatch");

  // The tab's address still says the approved site but the document it holds is another one.
  const swapped = boot({ onFrame: frames() });
  swapped.state.docOrigin = "https://evil.test";
  const b = await swapped.run({ op: "act", step: click });
  assert.equal(b.error.code, "origin_mismatch");
  for (const ext of [elsewhere, swapped]) {
    assert.equal(ext.frameCalls.filter((c) => c.hq === "act").length, 0, "no step reached the page");
  }
});

test("a trusted fill fails closed when focus moves after it was confirmed", async () => {
  let confirms = 0;
  const ext = boot({
    onFrame: frames({
      locate: () => ({ ok: true, x: 1, y: 1 }),
      confirm_focus: () =>
        ++confirms === 1 ? { ok: true } : { ok: false, code: "focus_mismatch", message: "focus moved" },
    }),
  });
  const res = await ext.run({ op: "act", step: { kind: "fill", ref: "e3", text: "secret", trusted: true } });
  assert.equal(JSON.stringify(res).includes('"focus_mismatch"'), true, JSON.stringify(res));
  assert.ok(!ext.cdpCalls.some((c) => c.method === "Input.insertText"), "nothing typed after focus moved");
});

test("a trusted click on a control something else covers is refused before any mouse event", async () => {
  const ext = boot({
    onFrame: frames({ locate: () => ({ ok: true, x: 10, y: 20, checked: false, covered: true }) }),
  });
  const res = await ext.run({ op: "act", step: { ...click, trusted: true } });
  assert.equal(res.result.ok, false);
  assert.equal(res.result.error.code, "target_covered");
  assert.deepEqual(mouseTypes(ext.cdpCalls), []);
  assert.equal(ext.log.detach, ext.log.attach);
});

test("two frames with one address, or a page element over the frame, stop a trusted click inside it", async () => {
  const framesList = [
    { frameId: 0, parentFrameId: -1, url: "https://example.com/a" },
    { frameId: 2, parentFrameId: 0, url: "https://pay.example.net/f" },
  ];
  const locate = () => ({ ok: true, x: 10, y: 20, checked: false });
  const ambiguous = boot({
    frames: framesList,
    onFrame: frames({
      locate,
      iframe_rect: () => ({ ok: false, code: "ambiguous_frame", message: "more than one frame has that address" }),
    }),
  });
  const a = await ambiguous.run({ op: "act", step: { kind: "click", ref: "f2:e1" } });
  assert.equal(a.result.error.code, "ambiguous_frame");
  assert.deepEqual(mouseTypes(ambiguous.cdpCalls), []);

  const covered = boot({
    frames: framesList,
    onFrame: frames({ locate, iframe_rect: () => ({ ok: true, x: 100, y: 50, covered: true }) }),
  });
  const c = await covered.run({ op: "act", step: { kind: "click", ref: "f2:e1" } });
  assert.equal(c.result.error.code, "target_covered");
  assert.deepEqual(mouseTypes(covered.cdpCalls), []);
  // The frame is asked about the point the click would land on, in the page's own coordinates.
  const asked = covered.frameCalls.find((f) => f.hq === "iframe_rect");
  assert.deepEqual([asked.px, asked.py], [10, 20]);
});

test("focus and fill never need the point checks: a covered or look-alike frame does not stop them", async () => {
  const framesList = [
    { frameId: 0, parentFrameId: -1, url: "https://example.com/a" },
    { frameId: 2, parentFrameId: 0, url: "https://pay.example.net/f" },
  ];
  const ext = boot({
    frames: framesList,
    onFrame: frames({
      locate: () => ({ ok: true, x: 10, y: 20, checked: false, covered: true }),
      iframe_rect: () => ({ ok: false, code: "ambiguous_frame", message: "two frames" }),
      confirm_focus: () => ({ ok: true }),
    }),
  });
  const res = await ext.run({ op: "act", step: { kind: "fill", ref: "f2:e1", text: "hi", trusted: true } });
  assert.equal(res.result.ok, true, JSON.stringify(res.result));
  assert.ok(ext.cdpCalls.some((c) => c.method === "Input.insertText"));
  assert.equal(ext.frameCalls.some((c) => c.hq === "iframe_rect"), false);
});

test("wait holds until the text shows, and says so when it never does", async () => {
  let asked = 0;
  const ext = boot({
    onFrame: frames({ has_text: () => ({ ok: true, found: ++asked > 2 }) }),
  });
  const met = await ext.run({ op: "wait", text: "Done" }, 3000);
  assert.equal(met.result.met, true);
  assert.ok(met.result.waited_ms > 0);
  const never = boot({ onFrame: frames({ has_text: () => ({ ok: true, found: false }) }) });
  const out = await never.run({ op: "wait", text: "Done", timeout_ms: 500 }, 3000);
  assert.equal(out.result.met, false);
  assert.equal(ext.log.attach + never.log.attach, 0, "waiting needs no debugger");
});

test("wait sees a popup the step before it opened", async () => {
  const ext = boot({ onFrame: frames() });
  await settle();
  ext.created({ id: 12, openerTabId: 7, pendingUrl: "https://example.com/popup" });
  const res = await ext.run({ op: "wait", new_tab: true }, 3000);
  assert.equal(res.result.met, true);
  assert.equal(res.result.new_tab_id, 12);
});

test("an HQ page is refused by the worker before any step, scrolling aside", async () => {
  const ext = boot({ onFrame: frames() });
  ext.state.hqApp = true;
  const res = await ext.run({ op: "act", step: click });
  assert.equal(res.error?.code ?? res.result?.error?.code, "hq_own_page");
  assert.equal(ext.frameCalls.some((c) => c.hq === "act"), false);
  assert.equal(ext.log.attach, 0);
  const scrolled = await ext.run({ op: "act", step: { kind: "scroll" } });
  assert.equal(scrolled.result.ok, true);
});

test("a helper's command is held to the lent sites at the moment it runs", async () => {
  const lent = ["https://example.com"];
  const off = boot({ onFrame: frames() });
  off.state.tab.url = "https://elsewhere.test/";
  for (const msg of [{ op: "look" }, { op: "act", step: click, expect_origin: "https://elsewhere.test" }]) {
    const res = await off.run({ ...msg, tab_id: 7, allowed_origins: lent });
    assert.equal(res.error?.code ?? res.result?.error?.code, "not_lent", msg.op);
  }
  const hq = boot({ onFrame: frames() });
  hq.state.hqApp = true;
  const read = await hq.run({ op: "look", tab_id: 7, allowed_origins: lent });
  assert.equal(read.error?.code, "not_lent");

  const on = boot({ onFrame: frames() });
  const res = await on.run({ op: "act", step: click, tab_id: 7, allowed_origins: lent });
  assert.equal(res.result.ok, true);
});

test("a step that leads a helper off its sites hands back nothing from the new page", async () => {
  let ext;
  ext = boot({
    onFrame: frames({
      act: () => {
        ext.state.tab.url = "https://elsewhere.test/secret?x=1";
        return { ok: true };
      },
    }),
  });
  const res = await ext.run({ op: "act", step: click, tab_id: 7, allowed_origins: ["https://example.com"] });
  assert.equal(res.result.diff.url, null);
  assert.deepEqual(res.result.diff.added, []);
  assert.deepEqual(res.result.diff.dialogs, []);
});

test("a step the page took but never answered is not run a second time", async () => {
  const ext = boot({
    onFrame: frames({ act: () => new Promise(() => {}), locate: () => ({ ok: true, x: 1, y: 1 }) }),
  });
  const res = await ext.run({ op: "act", step: click }, 7000);
  assert.equal(res.result.ok, false);
  assert.equal(res.result.error.code, "unconfirmed");
  assert.match(res.result.error.message, /may have worked/);
  assert.deepEqual(mouseTypes(ext.cdpCalls), [], "the button was pressed again");
  assert.equal(ext.frameCalls.filter((c) => c.hq === "act").length, 1);
});

test("a page with no reader left to take the step still gets it through the debugger", async () => {
  const ext = boot({
    onFrame: frames({
      act: () => {
        throw new Error("Could not establish connection. Receiving end does not exist.");
      },
      locate: () => ({ ok: true, x: 1, y: 1, checked: false }),
    }),
  });
  const res = await ext.run({ op: "act", step: click });
  assert.equal(res.result.ok, true);
  assert.equal(res.result.steps[0].tier, "B");
});

test("a page stopped by a message box is named as busy instead of hanging the read", async () => {
  const ext = boot();
  ext.chrome.tabs.sendMessage = () => new Promise(() => {});
  ext.chrome.scripting.executeScript = () => new Promise(() => {});
  const res = await ext.run({ op: "look", tab_id: 7 }, 8000);
  assert.equal(res.error.code, "page_busy");
});

test("back goes back in the tab, and says the page loaded anew", async () => {
  const ext = boot({ onFrame: frames() });
  const res = await ext.run({ op: "act", step: { kind: "back" } });
  assert.equal(res.result.ok, true);
  assert.equal(ext.state.went, "back");
  assert.match(res.result.steps[0].note, /loaded anew/);
  ext.state.noHistory = true;
  const none = await ext.run({ op: "act", step: { kind: "back" } });
  assert.equal(none.result.error.code, "no_history");
});

test("a step after which the reader is gone says to look again", async () => {
  const ext = boot({ onFrame: frames({ act_end: () => ({ ok: false, code: "no_baseline" }) }) });
  const res = await ext.run({ op: "act", step: click });
  assert.match(res.result.steps[0].note, /loaded anew/);
});

test("two commands that need one tab's debugger take turns", async () => {
  const ext = boot({ onFrame: frames({ locate: () => ({ ok: true, x: 1, y: 1 }) }) });
  await settle();
  ext.sent.length = 0;
  ext.deliver({ type: "cmd", id: "listen", op: "console_errors", wait_ms: 120 });
  await settle(20);
  const origin = "https://example.com";
  ext.deliver({ type: "cmd", id: "press", op: "act", expect_origin: origin, step: { ...click, trusted: true } });
  await settle(700);
  const results = ext.sent.filter((m) => m.type === "cmd_result");
  assert.deepEqual(results.map((m) => m.id), ["listen", "press"]);
  assert.equal(results[1].result.ok, true, JSON.stringify(results[1]));
  assert.equal(ext.log.attach, 2);
  assert.equal(ext.log.detach, 2);
});

test("a long page says where to read on, across frames, and stops at a cut frame", async () => {
  const asked = [];
  const ext = boot({
    frames: [
      { frameId: 0, parentFrameId: -1, url: "https://example.com/a" },
      { frameId: 2, parentFrameId: 0, url: "https://example.com/f" },
    ],
    onFrame: (req, frameId) => {
      if (req.hq !== "look") return { ok: true };
      asked.push([frameId, req.from]);
      return { found: true, url: "https://example.com/a", title: "T", lines: ["one", "two"], skipped: 4, truncated: true };
    },
  });
  const res = await ext.run({ op: "look", from: 4 });
  assert.deepEqual(asked, [[0, 4]], "the frame after a cut one waits for the next read");
  assert.equal(res.result.next_from, 6);
  assert.equal(res.result.truncated, true);
});

test("tabs a helper is working in are named as its group", async () => {
  const ext = boot({ tab: { groupId: 3 } });
  ext.chrome.tabGroups = { query: async () => [{ id: 3, title: "HQ hs-1" }, { id: 4, title: "Holiday" }] };
  const res = await ext.run({ op: "tabs" });
  assert.equal(res.result.tabs[0].group, "HQ hs-1");
});
