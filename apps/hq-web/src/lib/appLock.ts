// The app lock (docs/plans/one-assistant.md, Phase 1): one PIN that HQ asks for when the app opens
// and after a few minutes away. The server checks the PIN and counts wrong ones; the unlock it
// hands back is what lets this app see Private chats in search. The lock screen is AppLockGate.
import { t, tn } from '~/strings'
import { hqFetch } from './hqAuth'
import { onUnlockChange, setLockedHandler, setUnlockToken, unlockToken } from './unlockToken'

export interface LockStatus {
  set: boolean
  /** Seconds before another PIN is checked, after too many wrong ones. */
  waitSecs: number
  unlocked: boolean
  /** Minutes away before the app asks again. */
  awayMinutes: number
}

/** What a PIN typed on the lock screen came to. */
export type UnlockOutcome =
  | { kind: 'open' }
  | { kind: 'wrong'; triesLeft: number; waitSecs: number }
  | { kind: 'wait'; waitSecs: number }
  | { kind: 'unreachable' }

const DEFAULT_AWAY_MINUTES = 5
/** Remembered across reloads so an app opened with HQ out of reach still shows the lock. Not a secret. */
const LOCK_SET_KEY = 'hq-lock-set'

export const MIN_PIN = 4
export const MAX_PIN = 8

/** Digits only, 4 to 8 of them: the same rule the server keeps. */
export function validPin(pin: string): boolean {
  return /^[0-9]{4,8}$/.test(pin)
}

export function toStatus(raw: { set?: boolean; wait_secs?: number; unlocked?: boolean; away_minutes?: number }): LockStatus {
  return {
    set: raw.set === true,
    waitSecs: Math.max(0, raw.wait_secs ?? 0),
    unlocked: raw.unlocked === true,
    awayMinutes: raw.away_minutes ?? DEFAULT_AWAY_MINUTES,
  }
}

/** What the server's answer to a PIN means. */
export function readUnlockAnswer(status: number, body: { wait_secs?: number; tries_left?: number }): UnlockOutcome {
  if (status === 403) return { kind: 'wrong', triesLeft: body.tries_left ?? 0, waitSecs: body.wait_secs ?? 0 }
  if (status === 429) return { kind: 'wait', waitSecs: body.wait_secs ?? 0 }
  return { kind: 'unreachable' }
}

/** True once the app has been away long enough that it should ask again. */
export function awayTooLong(hiddenAt: number | null, now: number, awayMinutes: number): boolean {
  return hiddenAt !== null && now - hiddenAt >= awayMinutes * 60_000
}

export function rememberLockSet(set: boolean) {
  try {
    if (set) localStorage.setItem(LOCK_SET_KEY, '1')
    else localStorage.removeItem(LOCK_SET_KEY)
  } catch {
    // Blocked storage: the server's answer is used alone.
  }
}

export function lockWasSet(): boolean {
  try {
    return localStorage.getItem(LOCK_SET_KEY) === '1'
  } catch {
    return false
  }
}

export async function fetchLockStatus(): Promise<LockStatus> {
  const res = await hqFetch('/api/lock')
  if (!res.ok) throw new Error(`lock status ${res.status}`)
  const status = toStatus(await res.json())
  rememberLockSet(status.set)
  // The server ended this unlock (idle, a new PIN, a restart): forget it here too.
  if (status.set && !status.unlocked && unlockToken()) setUnlockToken(null)
  return status
}

async function postJson(url: string, body: unknown): Promise<Response> {
  return hqFetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
}

/** Sends a PIN typed on the lock screen. */
export async function unlockWithPin(pin: string): Promise<UnlockOutcome> {
  let res: Response
  try {
    res = await postJson('/api/lock/unlock', { pin })
  } catch {
    return { kind: 'unreachable' }
  }
  const body = await res.json().catch(() => ({}))
  if (res.ok && typeof body.unlock === 'string') {
    setUnlockToken(body.unlock)
    return { kind: 'open' }
  }
  return readUnlockAnswer(res.status, body)
}

/** Sets the PIN, or changes it when `current` is the one in use. Leaves this app unlocked. */
export async function savePin(pin: string, current = ''): Promise<UnlockOutcome> {
  const res = await postJson('/api/lock/pin', { pin, current })
  const body = await res.json().catch(() => ({}))
  if (res.ok && typeof body.unlock === 'string') {
    setUnlockToken(body.unlock)
    rememberLockSet(true)
    return { kind: 'open' }
  }
  return readUnlockAnswer(res.status, body)
}

/** Turns the lock off. */
export async function removePin(current: string): Promise<UnlockOutcome> {
  const res = await postJson('/api/lock/remove', { current })
  if (res.ok) {
    setUnlockToken(null)
    rememberLockSet(false)
    return { kind: 'open' }
  }
  return readUnlockAnswer(res.status, await res.json().catch(() => ({})))
}

/** The words for a PIN the server refused. */
export function refusalLine(outcome: Exclude<UnlockOutcome, { kind: 'open' }>): string {
  if (outcome.kind === 'unreachable') return t('lock_cant_reach')
  if (outcome.kind === 'wait' || (outcome.kind === 'wrong' && outcome.waitSecs > 0)) return t('lock_wait', { seconds: outcome.waitSecs })
  if (outcome.kind === 'wrong' && outcome.triesLeft > 0) return tn('lock_wrong', outcome.triesLeft)
  return t('lock_wrong_no_tries')
}

// Set by the gate: shows the lock screen.
let lockListener: (() => void) | null = null

export function onLockNow(listener: () => void): () => void {
  lockListener = listener
  return () => {
    if (lockListener === listener) lockListener = null
  }
}

/** Locks the app now: forgets the unlock here and ends it on the server. */
export function lockNow() {
  const had = unlockToken()
  setUnlockToken(null)
  if (had) void hqFetch('/api/lock/lock', { method: 'POST', headers: { 'X-HQ-Unlock': had } }).catch(() => undefined)
  lockListener?.()
}

// Any request HQ answers with 423 shows the lock screen.
setLockedHandler(lockNow)

export { onUnlockChange, unlockToken }
