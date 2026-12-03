// "While you were away": what happened in the chat's absence, shown once when the person comes back after a while.
// When they last left is kept in this browser and goes nowhere else; Clear moves it to now.

import type { NotificationItem } from './notificationsApi'

/** Away for less than this and nothing is worth a card. */
export const AWAY_MIN_MS = 30 * 60 * 1000
/** Rows the card shows before "and N more". */
export const AWAY_ROWS = 3
const KEY = 'hq-away-seen'

/** When the person last left, or null on a first visit or with storage blocked. */
export function readLeftAt(): number | null {
  try {
    const raw = window.localStorage.getItem(KEY)
    const n = raw === null ? Number.NaN : Number.parseInt(raw, 10)
    return Number.isFinite(n) && n > 0 ? n : null
  } catch {
    return null
  }
}

export function writeLeftAt(at: number): void {
  try {
    window.localStorage.setItem(KEY, String(at))
  } catch {
    // Without storage the card simply never shows.
  }
}

export interface AwayView {
  /** When the person left. */
  since: number
  rows: NotificationItem[]
  /** Updates beyond the rows shown. */
  more: number
}

/** The card for a return at `now`, or null when the person was not away long enough or nothing new happened. Newest first. */
export function awayView(items: NotificationItem[], leftAt: number | null, now: number): AwayView | null {
  if (leftAt === null || now - leftAt < AWAY_MIN_MS) return null
  const fresh = items
    .filter((i) => i.kind === 'value_item' && i.state === 'pending' && Date.parse(i.created_at) > leftAt)
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))
  if (fresh.length === 0) return null
  return { since: leftAt, rows: fresh.slice(0, AWAY_ROWS), more: Math.max(0, fresh.length - AWAY_ROWS) }
}
