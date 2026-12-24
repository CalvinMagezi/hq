// A page left open across an update still names the old build's code files, which are gone.
// Opening a screen it has not loaded yet then fails. One reload picks up the new build.

import { fetchHello } from './hello'

const RELOAD_KEY = 'hq-stale-build-reload'
/** Long enough that a build which really is broken shows its error instead of reloading forever. */
const RELOAD_GUARD_MS = 30_000

// Safari, Chrome and Firefox each word a failed dynamic import differently.
const STALE_BUILD_MESSAGES = [
  /importing a module script failed/i,
  /failed to fetch dynamically imported module/i,
  /error loading dynamically imported module/i,
  /unable to preload css/i,
]

export function isStaleBuildError(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error ?? '')
  return STALE_BUILD_MESSAGES.some((pattern) => pattern.test(message))
}

type GuardStore = Pick<Storage, 'getItem' | 'setItem'>

/** Reloads unless it just did. False means the caller should show the error. */
export function reloadOnceForNewBuild(store: GuardStore, now: number, reload: () => void): boolean {
  try {
    const last = Number(store.getItem(RELOAD_KEY) ?? 0)
    if (now - last < RELOAD_GUARD_MS) return false
    store.setItem(RELOAD_KEY, String(now))
  } catch {
    // Without the guard a reload could repeat forever, so the error is shown instead.
    return false
  }
  reload()
  return true
}

/** What came of a page whose code would not load: a reload is on its way, HQ is not answering, or the page is broken. */
export type Recovery = 'reloading' | 'down' | 'broken'

/**
 * A code file fails to load for two reasons. After an update the old build's files are gone, and a reload fixes it.
 * While HQ is stopped or restarting nothing loads, and a reload would trade a working page for the browser's own error
 * page. So HQ is asked first.
 */
export async function recoverFrom(hqAnswers: () => Promise<boolean>, reload: () => boolean): Promise<Recovery> {
  if (!(await hqAnswers())) return 'down'
  return reload() ? 'reloading' : 'broken'
}

let recovering: Promise<Recovery> | null = null

/** Asks once for everything that failed together. */
export function recoverPage(): Promise<Recovery> {
  recovering ??= recoverFrom(
    async () => (await fetchHello()) !== null,
    () => reloadOnceForNewBuild(window.sessionStorage, Date.now(), () => window.location.reload()),
  ).finally(() => {
    recovering = null
  })
  return recovering
}

/** The router reloads by itself on a failed page, without asking HQ, unless it has already done so for that message. */
const routerReloadKey = (message: string) => `tanstack_router_reload:${message}`

let warming = false

/** Vite reports a failed code-file load here before the route ever sees it. */
export function installStaleBuildRecovery(): void {
  window.addEventListener('vite:preloadError', (event) => {
    try {
      window.sessionStorage.setItem(routerReloadKey(event.payload?.message ?? ''), '1')
    } catch {
      // Blocked storage: the router does not reload then either.
    }
    // Code fetched ahead of need (`warmScreens`) never reloads a page someone is using.
    if (!warming) void recoverPage()
  })
}

/** Runs `load` with failures left for the moment the screen is really opened. */
export async function whileWarming(load: () => Promise<unknown>): Promise<void> {
  warming = true
  try {
    await load()
  } catch {
    // Opening the screen tries again and says what is wrong.
  } finally {
    warming = false
  }
}
