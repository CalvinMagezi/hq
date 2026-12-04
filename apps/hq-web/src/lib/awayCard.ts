// "While you were away": what happened in the chat's absence, shown once when the person comes back after a while.
// When they last left is kept in this browser and goes nowhere else; Clear moves it to now.

import type { NotificationItem } from './notificationsApi'
import type { TopicItem } from './topicsApi'
import { tn, t } from '~/strings'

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

/** Topics that folded while the person was away: how many, how long they were gone, and the events that undo those folds. */
export interface AwayFolds {
  topics: number
  away: number
  /** One per fold, deduplicated. Empty when the server did not say which events made the folds. */
  undoEvents: number[]
  /** Every fold of this return has an event, so Undo can put all of them back. */
  undoable: boolean
}

/** The folds of a return, from the cards in the drawn list that were folded after the person left. */
export function awayFolds(items: TopicItem[], leftAt: number | null, now: number): AwayFolds | null {
  if (leftAt === null || now - leftAt < AWAY_MIN_MS) return null
  const folded = new Map<string, number | undefined>()
  for (const i of items) {
    if (i.kind !== 'card' || !(Date.parse(i.foldedAt) > leftAt)) continue
    folded.set(i.topic.id, i.undoEvent)
  }
  if (folded.size === 0) return null
  const undoEvents = [...new Set([...folded.values()].filter((x): x is number => x !== undefined))]
  return { topics: folded.size, away: now - leftAt, undoEvents, undoable: undoEvents.length > 0 && [...folded.values()].every((x) => x !== undefined) }
}

/** The return as the card draws it: the folds, then what happened. Null when neither has anything to say. */
export interface AwayCardView extends AwayView {
  folds: AwayFolds | null
}

export function awayCardView(view: AwayView | null, folds: AwayFolds | null, leftAt: number | null): AwayCardView | null {
  if (!view && !folds) return null
  return { since: view?.since ?? leftAt ?? 0, rows: view?.rows ?? [], more: view?.more ?? 0, folds }
}

/** "1 h 04 min", or "45 min" under an hour. Seconds are never shown. */
export function awayTime(ms: number): string {
  const total = Math.max(1, Math.round(ms / 60_000))
  const h = Math.floor(total / 60)
  const m = total % 60
  return h > 0 ? t('topic_away_hm', { h, m: String(m).padStart(2, '0') }) : t('topic_away_m', { m })
}

/** "Away 1 h 04 min. Folded into 3 topics." */
export const foldLine = (f: AwayFolds): string => `${t('topic_away_head', { time: awayTime(f.away) })} ${tn('topic_away_folded', f.topics)}`
