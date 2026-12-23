import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { arch as hostArch, platform as hostOs } from "node:os";
import { parsePublicKey, verifyMinisign } from "./minisign.js";

export const DEFAULT_REPO = "CalvinMagezi/hq";
export const RELEASE_BASE = "https://github.com";
const MAX_MANIFEST_BYTES = 1024 * 1024;

// Matches release/minisign.pub in the repository; a release signed by any other key is refused.
export const PUBLIC_KEY_TEXT = `untrusted comment: minisign public key 51FDC63C4F4E8BD2
RWTSi05PPMb9UVVnGilhLWT7h/mjQ1VjfAEXszxJB/Er8UEsCXFc3o1/
`;

// Release artifacts are named hq-<version>-<os>-<arch>.tar.gz. linux-x86_64 is the
// original name and must never change; the others were added later.
export const PREBUILT_PLATFORMS = ["linux-x86_64", "linux-aarch64", "darwin-aarch64", "darwin-x86_64"];
const OS_NAMES = { linux: "linux", darwin: "darwin" };
const ARCH_NAMES = { x64: "x86_64", arm64: "aarch64" };

/** True when this process is an x64 build running under Rosetta 2 on an Apple Silicon Mac. */
export function runsUnderRosetta() {
  try {
    const out = execFileSync("sysctl", ["-n", "sysctl.proc_translated"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    return out.trim() === "1";
  } catch {
    return false;
  }
}

/**
 * Maps Node's os.platform() and os.arch() to the artifact platform name, or null when unknown.
 * An x64 Node under Rosetta on macOS reports x64 on an arm64 machine, so it gets the arm64 build.
 */
export function platformKey(os = hostOs(), arch = hostArch(), translated = runsUnderRosetta) {
  if (os === "darwin" && arch === "x64" && translated()) arch = "arm64";
  return OS_NAMES[os] && ARCH_NAMES[arch] ? `${OS_NAMES[os]}-${ARCH_NAMES[arch]}` : null;
}

export const hasPrebuiltFor = (platform) => PREBUILT_PLATFORMS.includes(platform);

const sha256 = (buffer) => createHash("sha256").update(buffer).digest("hex");

async function fetchBytes(url, limit) {
  const response = await fetch(url, { redirect: "follow" });
  if (!response.ok) throw Object.assign(new Error(`GET ${url} failed: HTTP ${response.status}`), { status: response.status });
  const bytes = Buffer.from(await response.arrayBuffer());
  if (bytes.length > limit) throw new Error(`${url} is larger than ${limit} bytes`);
  return bytes;
}

/** Fetches and fully verifies the channel pointer and manifest. Returns what to download. */
export async function resolveRelease({ repo, channel, platform = platformKey(), fetchFile = fetchBytes, publicKeyText = PUBLIC_KEY_TEXT }) {
  if (!/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(repo)) throw new Error("repo must look like owner/name");
  if (!/^[A-Za-z0-9_.-]+$/.test(channel)) throw new Error("channel must be a plain name");
  const key = parsePublicKey(publicKeyText);
  const base = `${RELEASE_BASE}/${repo}/releases/download`;
  // Mac builds are published after the release, with a pointer of their own. The usual one is read
  // only where the Mac's does not exist (a release from before the split).
  let pointerUrl = `${base}/channel-${channel}/channel-${channel}.json`;
  let pointerBytes;
  if (platform?.startsWith("darwin-")) {
    const own = `${base}/channel-${channel}/channel-${channel}-${platform}.json`;
    pointerBytes = await fetchFile(own, MAX_MANIFEST_BYTES).catch((error) => {
      if (error.status === 404) return undefined;
      throw error;
    });
    if (pointerBytes) pointerUrl = own;
  }
  pointerBytes ??= await fetchFile(pointerUrl, MAX_MANIFEST_BYTES);
  const pointerSig = (await fetchFile(`${pointerUrl}.minisig`, MAX_MANIFEST_BYTES)).toString();
  if (!verifyMinisign(pointerBytes, pointerSig, key)) throw new Error("channel pointer signature does not verify");
  const pointer = JSON.parse(pointerBytes.toString());
  if (pointer.channel !== channel) throw new Error("channel pointer is for a different channel");
  if (typeof pointer.manifest_url !== "string" || !pointer.manifest_url.startsWith(`${base}/`)) {
    throw new Error("channel pointer points outside the release repository");
  }
  const tail = pointer.manifest_url.slice(base.length + 1);
  if (/(\.\.|\/\/|\\|\?|#|@|%2[eEfF]|%5[cC]|%00)/.test(tail)) throw new Error("channel pointer URL looks unsafe");

  const manifestBytes = await fetchFile(pointer.manifest_url, MAX_MANIFEST_BYTES);
  if (sha256(manifestBytes) !== pointer.manifest_sha256) throw new Error("manifest does not match the channel pointer");
  const manifestSig = (await fetchFile(`${pointer.manifest_url}.minisig`, MAX_MANIFEST_BYTES)).toString();
  if (!verifyMinisign(manifestBytes, manifestSig, key)) throw new Error("manifest signature does not verify");
  const manifest = JSON.parse(manifestBytes.toString());
  if (manifest.version !== pointer.version) throw new Error("manifest version differs from the pointer");
  if (!/^[A-Za-z0-9._+-]+$/.test(manifest.version)) throw new Error("unexpected version string");

  return {
    version: manifest.version,
    gitSha: manifest.git_sha,
    platform,
    artifact: selectArtifact(manifest, pointer.manifest_url, platform),
  };
}

/** The manifest's binary for `platform` with its download URL, or undefined when that platform is not published. */
export function selectArtifact(manifest, manifestUrl, platform) {
  if (!platform) return undefined;
  const name = `hq-${manifest.version}-${platform}.tar.gz`;
  const artifact = manifest.artifacts?.find((a) => a.name === name);
  return (
    artifact && {
      name,
      sha256: artifact.sha256,
      size: artifact.size,
      url: `${manifestUrl.slice(0, manifestUrl.lastIndexOf("/"))}/${name}`,
    }
  );
}

export async function downloadArtifact(artifact, fetchFile = fetchBytes) {
  const bytes = await fetchFile(artifact.url, artifact.size + 1);
  if (bytes.length !== artifact.size) throw new Error(`size mismatch for ${artifact.name}`);
  if (sha256(bytes) !== artifact.sha256) throw new Error(`checksum mismatch for ${artifact.name}`);
  return bytes;
}
