// When the chat socket tries again, and what tells it not to wait. The same numbers as the phone's
// ReconnectPolicy: 1, 2, 4 s, capped at 8 s while HQ starts or restarts and at 15 s otherwise.

export const STARTING_CAP_MS = 8_000
export const MAX_WAIT_MS = 15_000
/** How often `/api/hello` is asked while HQ is known to be on its way back. */
export const RETURNING_POLL_MS = 1_000
const DEFAULT_RESTART_SECS = 20
/** A restart that runs a little over is still a restart. */
const RESTART_GRACE_SECS = 10

/** The wait before try number `attempt` (0 first), give or take a fifth so tabs do not all return at once. */
export function socketDelayMs(attempt: number, soon: boolean, roll: number = Math.random()): number {
  const base = Math.min(1000 * 2 ** attempt, soon ? STARTING_CAP_MS : MAX_WAIT_MS)
  return Math.round(base * (0.8 + 0.4 * roll))
}

let restartingUntil = 0
let starting = false
let helloWasDown = false
const changed = new Set<() => void>()
const kickers = new Set<() => void>()

function setRestartingUntil(until: number) {
  if (restartingUntil === until) return
  restartingUntil = until
  for (const l of changed) l()
}

/** HQ sent `system:restarting`: it is about to go and expects to be back within `expectedSecs`. */
export function noteRestarting(expectedSecs: unknown, now: number = Date.now()) {
  const secs = typeof expectedSecs === 'number' && expectedSecs > 0 ? Math.min(expectedSecs, 600) : DEFAULT_RESTART_SECS
  setRestartingUntil(now + (secs + RESTART_GRACE_SECS) * 1000)
}

/** The socket is open again: the restart is over. */
export function clearRestarting() {
  setRestartingUntil(0)
}

export function restartDeadline(): number {
  return restartingUntil
}

export function onRestartChange(listener: () => void): () => void {
  changed.add(listener)
  return () => changed.delete(listener)
}

/** Whether HQ is starting or restarting, as far as the page knows. */
export function returningSoon(now: number = Date.now()): boolean {
  return starting || now < restartingUntil
}

/** What each `/api/hello` found. HQ answering again after it did not tells the socket to try now. */
export function noteHello(answered: boolean, isStarting: boolean) {
  starting = isStarting
  if (!answered || isStarting) {
    helloWasDown = true
    return
  }
  if (!helloWasDown) return
  helloWasDown = false
  for (const kick of kickers) kick()
}

/** The socket provider listens here. */
export function onSocketKick(kick: () => void): () => void {
  kickers.add(kick)
  return () => kickers.delete(kick)
}
