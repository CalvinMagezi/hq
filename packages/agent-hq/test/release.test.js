import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { parsePublicKey, verifyMinisign } from "../lib/minisign.js";
import { PUBLIC_KEY_TEXT, RELEASE_BASE, downloadArtifact, resolveRelease } from "../lib/release.js";

const fixtures = join(dirname(fileURLToPath(import.meta.url)), "fixtures");
const read = (name) => readFileSync(join(fixtures, name));
const key = parsePublicKey(PUBLIC_KEY_TEXT);

test("a real release manifest verifies against the embedded key", () => {
  assert.equal(verifyMinisign(read("manifest.json"), read("manifest.json.minisig").toString(), key), true);
});

test("a real channel pointer verifies", () => {
  assert.equal(verifyMinisign(read("channel-stable.json"), read("channel-stable.json.minisig").toString(), key), true);
});

test("a tampered manifest does not verify", () => {
  const tampered = Buffer.from(read("manifest.json").toString().replace("0.9.1", "0.9.9"));
  assert.equal(verifyMinisign(tampered, read("manifest.json.minisig").toString(), key), false);
});

test("a different key does not verify", () => {
  const other = parsePublicKey(`untrusted comment: x\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n`);
  assert.equal(verifyMinisign(read("manifest.json"), read("manifest.json.minisig").toString(), other), false);
});

function fakeFetch(files) {
  return async (url) => {
    const bytes = files[url];
    if (!bytes) throw Object.assign(new Error(`unexpected fetch ${url}`), { status: 404 });
    return Buffer.from(bytes);
  };
}

function releaseFiles(overrides = {}) {
  const repo = "CalvinMagezi/hq";
  const base = `${RELEASE_BASE}/${repo}/releases/download`;
  const manifest = read("manifest.json");
  const pointer = JSON.parse(read("channel-stable.json").toString());
  const manifestUrl = `${base}/v0.9.1-main.5/manifest.json`;
  return {
    repo,
    files: {
      [`${base}/channel-stable/channel-stable.json`]: read("channel-stable.json"),
      [`${base}/channel-stable/channel-stable.json.minisig`]: read("channel-stable.json.minisig"),
      [pointer.manifest_url]: manifest,
      [`${pointer.manifest_url}.minisig`]: read("manifest.json.minisig"),
      ...overrides,
    },
    manifestUrl,
  };
}

test("resolveRelease refuses a pointer whose manifest hash does not match", async () => {
  // main.5's pointer hash does not match main.6's manifest fixture, which is exactly the tampering case.
  const { repo, files } = releaseFiles();
  await assert.rejects(resolveRelease({ repo, channel: "stable", fetchFile: fakeFetch(files) }), /does not match the channel pointer|version differs/);
});

test("a Mac asks for its own pointer first, and reads the usual one only where there is none", async () => {
  const base = `${RELEASE_BASE}/a/b/releases/download/channel-main/channel-main`;
  const asked = [];
  const fetchFile = (status) => async (url) => {
    asked.push(url);
    throw Object.assign(new Error(`GET ${url}`), { status });
  };
  const resolve = (platform, status) => resolveRelease({ repo: "a/b", channel: "main", platform, fetchFile: fetchFile(status) });

  await assert.rejects(resolve("darwin-aarch64", 404));
  assert.deepEqual(asked, [`${base}-darwin-aarch64.json`, `${base}.json`]);

  asked.length = 0;
  await assert.rejects(resolve("darwin-aarch64", 500));
  assert.deepEqual(asked, [`${base}-darwin-aarch64.json`]);

  asked.length = 0;
  await assert.rejects(resolve("linux-x86_64", 404));
  assert.deepEqual(asked, [`${base}.json`]);
});

test("resolveRelease rejects bad repo and channel names", async () => {
  await assert.rejects(resolveRelease({ repo: "no-slash", channel: "stable" }), /repo must look like/);
  await assert.rejects(resolveRelease({ repo: "a/b", channel: "../x" }), /channel must be a plain name/);
});

test("downloadArtifact checks size and checksum", async () => {
  const body = Buffer.from("hello");
  const artifact = { name: "a", url: "u", size: body.length, sha256: createHash("sha256").update(body).digest("hex") };
  assert.deepEqual(await downloadArtifact(artifact, async () => body), body);
  await assert.rejects(downloadArtifact({ ...artifact, sha256: "0".repeat(64) }, async () => body), /checksum mismatch/);
  await assert.rejects(downloadArtifact({ ...artifact, size: 99 }, async () => body), /size mismatch/);
});

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync, readFileSync as readText } from "node:fs";
import { tmpdir } from "node:os";
import { extractBinary } from "../lib/install.js";

function tarball(files) {
  const dir = mkdtempSync(join(tmpdir(), "tb-"));
  for (const [name, body] of Object.entries(files)) writeFileSync(join(dir, name), body);
  const out = join(dir, "out.tar.gz");
  execFileSync("tar", ["-czf", out, "-C", dir, ...Object.keys(files)]);
  return readText(out);
}

test("extractBinary installs a single hq file and refuses archives with anything else", () => {
  const dest = mkdtempSync(join(tmpdir(), "dest-"));
  extractBinary(tarball({ hq: "#!/bin/sh\necho ok\n" }), { dir: join(dest, "bin"), file: join(dest, "bin", "hq") });
  assert.ok(existsSync(join(dest, "bin", "hq")));
  assert.throws(
    () => extractBinary(tarball({ hq: "x", extra: "y" }), { dir: dest, file: join(dest, "hq2") }),
    /exactly one file/,
  );
});

test("the embedded key matches release/minisign.pub in the repository", () => {
  const repoKey = readText(join(fixtures, "..", "..", "..", "..", "release", "minisign.pub"), "utf8");
  assert.deepEqual(parsePublicKey(repoKey), parsePublicKey(PUBLIC_KEY_TEXT));
});

import { PREBUILT_PLATFORMS, hasPrebuiltFor, platformKey, selectArtifact } from "../lib/release.js";
import { hasPrebuilt } from "../lib/install.js";

const MANIFEST_URL = `${RELEASE_BASE}/CalvinMagezi/hq/releases/download/v1.0.0-main.9/manifest.json`;
const multiPlatformManifest = () => ({
  version: "1.0.0-main.9",
  artifacts: [...PREBUILT_PLATFORMS, "freebsd-x86_64"].map((p, i) => ({
    name: `hq-1.0.0-main.9-${p}.tar.gz`,
    sha256: String(i).repeat(64),
    size: 100 + i,
  })),
});

test("platformKey maps Node os and arch to artifact platform names", () => {
  assert.equal(platformKey("linux", "x64"), "linux-x86_64");
  assert.equal(platformKey("linux", "arm64"), "linux-aarch64");
  assert.equal(platformKey("darwin", "arm64"), "darwin-aarch64");
  assert.equal(platformKey("darwin", "x64", () => false), "darwin-x86_64");
  assert.equal(platformKey("win32", "x64"), null);
  assert.equal(platformKey("linux", "ia32"), null);
});

test("prebuilt binaries exist for Linux x64 and arm64 and for both Mac architectures", () => {
  for (const p of ["linux-x86_64", "linux-aarch64", "darwin-aarch64", "darwin-x86_64"]) assert.equal(hasPrebuilt(p), true, p);
  for (const p of ["freebsd-x86_64", null]) assert.equal(hasPrebuilt(p), false, String(p));
  assert.equal(hasPrebuiltFor("linux-x86_64"), true);
});

test("selectArtifact picks the artifact and URL for each platform", () => {
  for (const [i, p] of PREBUILT_PLATFORMS.entries()) {
    const picked = selectArtifact(multiPlatformManifest(), MANIFEST_URL, p);
    assert.equal(picked.name, `hq-1.0.0-main.9-${p}.tar.gz`);
    assert.equal(picked.size, 100 + i);
    assert.equal(picked.url, MANIFEST_URL.replace("manifest.json", picked.name));
  }
});

test("the linux-x86_64 artifact name is unchanged and found in a real single-platform manifest", () => {
  const manifest = JSON.parse(read("manifest.json").toString());
  const picked = selectArtifact(manifest, MANIFEST_URL, "linux-x86_64");
  assert.equal(picked.name, "hq-0.9.1-main.6-linux-x86_64.tar.gz");
  assert.equal(selectArtifact(manifest, MANIFEST_URL, "darwin-aarch64"), undefined);
  assert.equal(selectArtifact(manifest, MANIFEST_URL, "linux-aarch64"), undefined);
  assert.equal(selectArtifact(manifest, MANIFEST_URL, null), undefined);
});

test("platformKey gives an x64 Node under Rosetta the arm64 build, and only on macOS", () => {
  const translated = () => true;
  const native = () => false;
  assert.equal(platformKey("darwin", "x64", translated), "darwin-aarch64");
  assert.equal(platformKey("darwin", "x64", native), "darwin-x86_64");
  assert.equal(platformKey("darwin", "arm64", translated), "darwin-aarch64");
  assert.equal(platformKey("linux", "x64", translated), "linux-x86_64");
  const probe = () => {
    throw new Error("the probe must only run for x64 on macOS");
  };
  assert.equal(platformKey("linux", "x64", probe), "linux-x86_64");
  assert.equal(platformKey("darwin", "arm64", probe), "darwin-aarch64");
});

import { chmodSync } from "node:fs";

const script = (output) => `#!/bin/sh\necho "${output}"\n`;

function existingInstall(dest) {
  const bin = join(dest, "bin");
  const file = join(bin, "hq");
  mkdirSync(bin, { recursive: true });
  writeFileSync(file, script("hq 0.9.0 (old)"));
  chmodSync(file, 0o755);
  return { dir: bin, file };
}

test("extractBinary runs the staged binary and swaps it in when it reports the release version", () => {
  const dest = existingInstall(mkdtempSync(join(tmpdir(), "dest-")));
  extractBinary(tarball({ hq: script("hq 1.2.3 (abc1234)") }), dest, { expectVersion: "1.2.3" });
  assert.match(execFileSync(dest.file, ["--version"], { encoding: "utf8" }), /1\.2\.3/);
  assert.equal(existsSync(join(dest.dir, ".hq.new")), false);
});

test("extractBinary keeps the old install and removes the staged file when the version is wrong", () => {
  const dest = existingInstall(mkdtempSync(join(tmpdir(), "dest-")));
  assert.throws(() => extractBinary(tarball({ hq: script("hq 9.9.9 (abc1234)") }), dest, { expectVersion: "1.2.3" }), /instead of version 1\.2\.3/);
  assert.match(readText(dest.file, "utf8"), /0\.9\.0 \(old\)/);
  assert.equal(existsSync(join(dest.dir, ".hq.new")), false);
});

test("extractBinary keeps the old install and mentions glibc and musl when the binary cannot run", () => {
  const dest = existingInstall(mkdtempSync(join(tmpdir(), "dest-")));
  assert.throws(() => extractBinary(tarball({ hq: "\u0000\u0001 not an executable" }), dest, { expectVersion: "1.2.3" }), /glibc.*musl/);
  assert.match(readText(dest.file, "utf8"), /0\.9\.0 \(old\)/);
  assert.equal(existsSync(join(dest.dir, ".hq.new")), false);
});

import { installFromSource } from "../lib/install.js";

function fakeCargo() {
  const calls = [];
  const run = (cmd, args) => {
    calls.push([cmd, ...args]);
    return { status: 0, stdout: "cargo 1.0.0" };
  };
  return { calls, run };
}

test("installFromSource builds the commit the signed release names, never the branch head", async () => {
  const sha = "0123456789abcdef0123456789abcdef01234567";
  const { calls, run } = fakeCargo();
  const seen = [];
  const resolve = async (opts) => {
    seen.push(opts);
    return { version: "1.2.3", gitSha: sha };
  };
  const out = await installFromSource({ repo: "owner/repo", channel: "stable", resolve, run, log: () => {} });
  assert.equal(out.rev, sha);
  assert.deepEqual(seen, [{ repo: "owner/repo", channel: "stable", platform: null }]);
  assert.deepEqual(calls.at(-1), ["cargo", "install", "--locked", "--git", "https://github.com/owner/repo.git", "--rev", sha, "hq-cli"]);
  assert.ok(!calls.flat().includes("--branch"));
});

test("installFromSource refuses a release without a full commit, and builds nothing when verification fails", async () => {
  for (const gitSha of [undefined, "main", "abc1234", "0123456789ABCDEF0123456789ABCDEF01234567"]) {
    const { calls, run } = fakeCargo();
    await assert.rejects(installFromSource({ resolve: async () => ({ version: "1", gitSha }), run, log: () => {} }), /full commit/);
    assert.equal(calls.length, 1, "only cargo --version ran");
  }
  const { calls, run } = fakeCargo();
  const failing = async () => {
    throw new Error("channel pointer signature does not verify");
  };
  await assert.rejects(installFromSource({ resolve: failing, run, log: () => {} }), /does not verify/);
  assert.equal(calls.length, 1);
});
