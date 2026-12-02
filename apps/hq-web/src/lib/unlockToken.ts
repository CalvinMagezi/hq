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
