import { hqJson } from './hqAuth'
import { t } from '~/strings'

/** What `GET /api/walk-away` says: off, or on until `ends_at` (unix seconds). */
export interface WalkAwayStatus {
  active: boolean
  ends_at?: number
}

export const fetchWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away')
export const extendWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away/extend', 'POST', {})
export const stopWalkAway = () => hqJson<WalkAwayStatus>('/api/walk-away/stop', 'POST', {})

const MS_PER_MINUTE = 60_000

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
