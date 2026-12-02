// The app lock's unlock, held in memory only: a reload, a closed tab or a killed app forgets it, so
// opening HQ again asks for the PIN. Kept apart from appLock.ts so hqAuth can attach it to every
// request without importing the lock's API (which imports hqAuth).

/** The header the server reads (crates/hq-web/src/app_lock_api.rs). */
export const UNLOCK_HEADER = 'X-HQ-Unlock'

let token: string | null = null
const listeners = new Set<() => void>()

export function unlockToken(): string | null {
  return token
}

export function setUnlockToken(next: string | null) {
  if (next === token) return
  token = next
  for (const l of listeners) l()
}

export function onUnlockChange(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** The chat socket's frame carrying this unlock; with no token it locks the socket again. */
export function unlockFrame(): { type: 'unlock'; token?: string } {
  return token ? { type: 'unlock', token } : { type: 'unlock' }
}

/** HQ answers 423 for a Private chat while the app is locked. */
export const HTTP_LOCKED = 423
let lockedHandler: (() => void) | null = null

/** Set by the app lock: what to do when HQ says a request needs the PIN. */
export function setLockedHandler(handler: (() => void) | null) {
  lockedHandler = handler
}

/** Called by hqFetch on a 423: the unlock ended on HQ (idle, or locked elsewhere). */
export function noteLocked() {
  lockedHandler?.()
}
