// What the Browser tests place says about real browser lanes. The runner writes one file per lane
// (`~/.hq/desktop/lanes/<id>.json`); the shell reads them into `View.lanes`, already cut to length.
// Everything here is pure so `bun test` runs it. A lane's words are data: drawn with textContent.
import { elapsed } from './format'
import type { BrowserLane, LaneState, View } from './types'

export const ACTIVE: LaneState[] = ['starting', 'running', 'waiting']

export const isActive = (l: BrowserLane): boolean => ACTIVE.includes(l.state)

const STATE: Record<LaneState, string> = {
  starting: 'Starting',
  running: 'Running',
  waiting: 'Waiting for you',
  passed: 'Passed',
  failed: 'Failed',
  stopped: 'Stopped',
}

export const stateWord = (s: LaneState): string => STATE[s]

/** `3 of 8`, `step 3`, or nothing before the first step. */
export function progress(l: BrowserLane): string {
  if (l.steps_total && l.steps_total > 0) return `${Math.min(l.steps_done, l.steps_total)} of ${l.steps_total}`
  return l.steps_done > 0 ? `step ${l.steps_done}` : ''
}

/** How long a lane has been going, or how long ago it ended. */
export function laneTime(l: BrowserLane, nowSecs: number): string {
  if (l.ended_at !== null && !isActive(l)) return `${elapsed(Math.max(0, nowSecs - l.ended_at))} ago`
  return l.started_at > 0 ? elapsed(Math.max(0, nowSecs - l.started_at)) : ''
}

/** A word for who started it. */
export function starter(l: BrowserLane): string {
  if (l.started_by === 'owner') return 'Started by you'
  if (l.started_by.startsWith('helper:')) return `Started by helper ${l.started_by.slice('helper:'.length)}`
  return 'Started by HQ'
}

export const engineWord = (l: BrowserLane): string => (l.engine === 'ekyuma' ? 'Ekyuma' : 'Chromium')

/** The lanes to list: those that wait for the person, then the others that are going, then the
 * ended ones with a failure first, each newest first. */
export function ordered(lanes: BrowserLane[]): BrowserLane[] {
  const rank = (l: BrowserLane) => (l.state === 'waiting' ? 0 : isActive(l) ? 1 : l.state === 'failed' ? 2 : 3)
  return [...lanes].sort((a, b) => rank(a) - rank(b) || b.started_at - a.started_at)
}

/** `2 running, 1 failed`: the lanes in a few words, or nothing when there are none. */
export function summary(lanes: BrowserLane[]): string {
  if (lanes.length === 0) return ''
  const n = (pred: (l: BrowserLane) => boolean) => lanes.filter(pred).length
  const waiting = n((l) => l.state === 'waiting')
  const going = n((l) => l.state === 'starting' || l.state === 'running')
  const failed = n((l) => l.state === 'failed')
  const passed = n((l) => l.state === 'passed')
  const bits = [waiting && `${waiting} waiting for you`, going && `${going} running`, failed && `${failed} failed`, passed && `${passed} passed`].filter(Boolean)
  return bits.length > 0 ? bits.join(', ') : `${lanes.length} stopped`
}

/** The one line the Overview shows about browser tests, or nothing when no lane exists. */
export function lanesLine(view: View): string {
  const s = summary(view.lanes ?? [])
  return s ? `Browser tests: ${s}` : ''
}
