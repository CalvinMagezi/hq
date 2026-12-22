import { hqJson } from './hqAuth'
import { t } from '~/strings'

/** What `GET /api/walk-away` says: off, or on until `ends_at` (unix seconds). `floor` is what still asks. */
export interface WalkAwayStatus {
  active: boolean
  ends_at?: number
  max_minutes: number
  floor: string[]
}

export const fetchWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away')
export const startWalkAway = (minutes: number, note: string) =>
  hqJson<WalkAwayStatus>('/api/walk-away', 'POST', note.trim() ? { minutes, note: note.trim() } : { minutes })
export const extendWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away/extend', 'POST', {})
export const stopWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away/stop', 'POST', {})

// The same presets and limits as the phone (ui/walkaway/WalkAwayLogic.kt); the server checks them again.
export const ONE_HOUR = 60
export const THREE_HOURS = 180
export const MORNING_HOUR = 7
export const MIN_MINUTES = 5
const MS_PER_MINUTE = 60_000

/** Minutes from `now` to the next `hour`:00 in the browser's zone; a morning under five minutes away means tomorrow's. */
export function minutesUntil(hour: number, now: Date): number {
  const at = new Date(now)
  at.setHours(hour, 0, 0, 0)
  if (Math.floor((at.getTime() - now.getTime()) / MS_PER_MINUTE) < MIN_MINUTES) at.setDate(at.getDate() + 1)
  return Math.floor((at.getTime() - now.getTime()) / MS_PER_MINUTE)
}

/** Minutes left until `endsAt` (unix seconds), rounded up the way the server counts them; never below zero. */
export function minutesLeft(endsAt: number, nowMs: number): number {
  return Math.max(0, Math.ceil((endsAt * 1000 - nowMs) / MS_PER_MINUTE))
}

/** "2 h 10 min" or "45 min". */
export function leftWords(minutes: number): string {
  const h = Math.floor(minutes / 60)
  const m = minutes % 60
  return h > 0 ? t('walk_away_left_hm', { h, m }) : t('walk_away_left_m', { m: Math.max(1, m) })
}
