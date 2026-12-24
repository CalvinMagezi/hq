export const SITE_URL = 'https://agent-hq.online';
export const REPO = 'https://github.com/CalvinMagezi/hq';
export const REPO_BLOB = `${REPO}/blob/main`;
export const LATEST_VERSION_NOTE = '0.9.x';
// The Android build the screenshots and the "Test version" marks were checked against.
export const CHECKED_BUILD = 1619;

export const links = {
  repo: REPO,
  releases: `${REPO}/releases`,
  changelog: `${REPO_BLOB}/CHANGELOG.md`,
  license: `${REPO_BLOB}/LICENSE`,
  securityPolicy: `${REPO_BLOB}/SECURITY.md`,
  reportVulnerability: `${REPO}/security/advisories/new`,
  issues: `${REPO}/issues`,
  contributing: `${REPO_BLOB}/CONTRIBUTING.md`,
  readme: `${REPO_BLOB}/README.md`,
  deployReadme: `${REPO_BLOB}/deploy/README.md`,
  hetznerDocs: `${REPO_BLOB}/docs/HETZNER.md`,
  firstRunDocs: `${REPO_BLOB}/docs/FIRST_RUN.md`,
  updateSystem: `${REPO_BLOB}/docs/UPDATE_SYSTEM.md`,
  agentSessions: `${REPO_BLOB}/docs/AGENT_SESSIONS.md`,
  personalAgents: `${REPO_BLOB}/docs/PERSONAL_AGENTS.md`,
  windows: `${REPO_BLOB}/docs/WINDOWS.md`,
  hqMobile: `${REPO_BLOB}/docs/HQ_MOBILE.md`,
  androidApp: `${REPO_BLOB}/apps/android/README.md`,
  desktopApp: `${REPO_BLOB}/docs/DESKTOP.md`,
  androidApk: `${REPO}/releases/latest/download/agent-hq-android.apk`,
  docker: `${REPO_BLOB}/docs/DOCKER.md`,
  pairing: `${REPO_BLOB}/docs/PAIRING.md`,
  joinMachine: `${REPO_BLOB}/docs/JOIN_A_MACHINE.md`,
  mcpAsk: `${REPO_BLOB}/docs/MCP_ASK.md`,
  nativeTasks: `${REPO_BLOB}/docs/plans/native-tasks.md`,
  officialKey: `${REPO_BLOB}/release/minisign.pub`,
  sec: {
    egress: `${REPO_BLOB}/docs/security/EGRESS.md`,
    webAuth: `${REPO_BLOB}/docs/security/WEB_AUTH.md`,
    bashSandbox: `${REPO_BLOB}/docs/security/BASH_SANDBOX.md`,
    promptInjection: `${REPO_BLOB}/docs/security/PROMPT_INJECTION.md`,
    webFetch: `${REPO_BLOB}/docs/security/WEB_FETCH.md`,
    selfUpdate: `${REPO_BLOB}/docs/security/SELF_UPDATE.md`,
    agentEnv: `${REPO_BLOB}/docs/security/AGENT_ENV_EXPOSURE.md`,
    releaseChecklist: `${REPO_BLOB}/docs/security/RELEASE_CHECKLIST.md`,
  },
  bun: 'https://bun.sh',
  rustup: 'https://rustup.rs',
  minisign: 'https://jedisct1.github.io/minisign/',
  tailscaleServe: 'https://tailscale.com/kb/1242/tailscale-serve',
} as const;

export const nav = [
  { href: '/', label: 'Home' },
  { href: '/architecture/', label: 'Architecture' },
  { href: '/compare/', label: 'Compare' },
  { href: '/get/', label: 'Get HQ' },
  { href: '/install/', label: 'Install' },
  { href: '/start/', label: 'Start' },
  { href: '/guides/', label: 'Guides' },
  { href: '/docs/', label: 'Docs' },
  { href: '/help/', label: 'Help' },
  { href: '/new/', label: 'What is new' },
  { href: '/security/', label: 'Security' },
] as const;

// The header carries the short list; the footer and sitemap carry every page.
export const HEADER_HREFS = ['/start/', '/guides/', '/docs/', '/security/'];

const RELEASES_API = 'https://api.github.com/repos/CalvinMagezi/hq/releases?per_page=1';
const BUILD_LOOKUP_MS = 4000;

// Read once at build time so the footer never carries a typed build number. The site is built
// in CI with network; a local build offline falls back to the version note instead of failing.
let buildLookup: Promise<{ tag: string; date: string }> | undefined;
export function latestBuild(): Promise<{ tag: string; date: string }> {
  buildLookup ??= lookupBuild();
  return buildLookup;
}

async function lookupBuild(): Promise<{ tag: string; date: string }> {
  const today = new Date().toISOString().slice(0, 10);
  try {
    const res = await fetch(RELEASES_API, { signal: AbortSignal.timeout(BUILD_LOOKUP_MS) });
    const [latest] = (await res.json()) as { tag_name: string }[];
    return { tag: latest.tag_name, date: today };
  } catch {
    return { tag: LATEST_VERSION_NOTE, date: today };
  }
}

const STABLE_POINTER = `${REPO}/releases/download/channel-stable/channel-stable.json`;

// The build number the main download serves, so a page can mark what it does not have yet. An
// offline build returns 0, which marks everything newer rather than promising it.
let stableLookup: Promise<number> | undefined;
export function stableBuild(): Promise<number> {
  stableLookup ??= lookupStable();
  return stableLookup;
}

async function lookupStable(): Promise<number> {
  try {
    const res = await fetch(STABLE_POINTER, { signal: AbortSignal.timeout(BUILD_LOOKUP_MS) });
    const { version } = (await res.json()) as { version: string };
    const build = version.match(/-main\.(\d+)$/);
    // A plain version is a release cut after every numbered build of its line.
    return build ? Number(build[1]) : Infinity;
  } catch {
    return 0;
  }
}
