// A paired computer's state in words: awake, asleep (seen a while ago) or offline.
import { t, tn } from '../../../../hq-web/src/strings'

/** One row of `GET /api/workbench/hosts`, the part this page reads. */
export interface HostRow {
  host: string
  state?: 'here' | 'awake' | 'asleep' | 'offline'
  last_seen?: number | null
}

export type HostTone = 'ready' | 'working' | 'needs'

const SECONDS_PER_MINUTE = 60
const MINUTES_PER_HOUR = 60
const HOURS_PER_DAY = 24
/** Under this a computer was seen "just now": a tick of the poll, not a real absence. */
const JUST_NOW_SECS = SECONDS_PER_MINUTE

/** How long ago `seen` was, in the shortest honest unit. A time in the future reads as just now. */
export function agoWords(seen: number, now: number): string {
  const secs = Math.max(0, now - seen)
  if (secs < JUST_NOW_SECS) return t('host_ago_now')
  const minutes = Math.floor(secs / SECONDS_PER_MINUTE)
  if (minutes < MINUTES_PER_HOUR) return t('host_ago_minutes', { n: minutes })
  const hours = Math.floor(minutes / MINUTES_PER_HOUR)
  if (hours < HOURS_PER_DAY) return t('host_ago_hours', { n: hours })
  return tn('host_ago_days', Math.floor(hours / HOURS_PER_DAY))
}

/** The words and tone for one computer's state. `last_seen` and `now` are unix seconds. */
export function hostStateWords(
  state: HostRow['state'],
  lastSeen: number | null | undefined,
  now: number,
): { text: string; tone: HostTone } {
  const seen = lastSeen ?? null
  if (state === 'here') return { text: t('host_state_here'), tone: 'ready' }
  if (state === 'awake') return { text: t('host_state_awake'), tone: 'ready' }
  if (state === 'asleep' && seen !== null) {
    return { text: t('host_state_asleep', { ago: agoWords(seen, now) }), tone: 'working' }
  }
  // An older HQ sends no state at all: say offline rather than nothing.
  if (seen === null) return { text: t('host_state_offline_never'), tone: 'needs' }
  return { text: t('host_state_offline', { ago: agoWords(seen, now) }), tone: 'needs' }
}
