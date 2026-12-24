import { hqJson } from './hqAuth'

/** What `GET /api/skip-permissions` says. No `ends_at` (unix seconds): on until turned off. */
export interface SkipPermissionsStatus {
  active: boolean
  ends_at?: number | null
  /** Steps that ran without a question since it was turned on. */
  ran?: number
  /** What waits for the owner even while it is on, one plain line each. */
  still_waits: string[]
}

export const fetchSkipPermissions = () => hqJson<SkipPermissionsStatus>('/api/skip-permissions')
/** `minutes` left out: on until turned off. */
export const turnOnSkipPermissions = (minutes?: number) =>
  hqJson<SkipPermissionsStatus>('/api/skip-permissions', 'POST', minutes === undefined ? {} : { minutes })
export const turnOffSkipPermissions = () => hqJson<SkipPermissionsStatus>('/api/skip-permissions/off', 'POST', {})

export const ONE_HOUR = 60
export const THREE_HOURS = 180
export const MORNING_HOUR = 7
/** The server's shortest timer; it checks again. */
export const MIN_MINUTES = 5
const MS_PER_MINUTE = 60_000

/** Minutes from `now` to the next `hour`:00 in the browser's zone; a morning under five minutes away means tomorrow's. */
export function minutesUntil(hour: number, now: Date): number {
  const at = new Date(now)
  at.setHours(hour, 0, 0, 0)
  if (Math.floor((at.getTime() - now.getTime()) / MS_PER_MINUTE) < MIN_MINUTES) at.setDate(at.getDate() + 1)
  return Math.floor((at.getTime() - now.getTime()) / MS_PER_MINUTE)
}
