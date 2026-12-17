// The lane list on the Helpers page: one row per coding-agent lane, with what is left of its allowance
// and what is running on it. Pure: the numbers come in, the rows come out. The server already decides
// warn, block, pace and expired (docs/LANE_QUOTAS.md); nothing here re-derives a threshold.

import { hqJson } from '~/lib/hqAuth'
import { helperState } from '~/components/sessions/SessionRow'
import type { HarnessSession } from '~/lib/sessionsApi'
import { agentName } from '~/lib/names'
import { t } from '~/strings'

export interface LaneWindow {
  label: string
  used_percent: number | null
  remaining?: string | null
  resets_at?: string | null
  warn: boolean
  block: boolean
  expired: boolean
  pace?: { projected_percent: number; status: 'on_pace' | 'over_pace' | 'over_pace_hard' } | null
}

export interface LaneReading {
  host: string
  lane: string
  account?: string | null
  windows: LaneWindow[]
  confidence: 'live' | 'stale' | 'unknown'
  reason?: string | null
  age_seconds: number
}

export interface LaneReport {
  enabled: boolean
  hosts: { host: string; reachable: boolean }[]
  lanes: LaneReading[]
}

export const fetchLaneQuotas = () => hqJson<LaneReport>('/api/lane-quotas')

/** The lane a helper's kind draws on: the server's own mapping (`lane_gate::lane_of_kind`); a profile is its own lane. */
export function laneOfHarness(harness: string): string {
  if (harness === 'claude-code') return 'claude'
  if (harness === 'github-copilot') return 'copilot'
  if (harness === 'antigravity') return 'agy'
  return harness
}

/** The helpers drawing on one lane, or all of them when no lane is picked. */
export const inLane = (sessions: HarnessSession[], lane: string | null) => (lane ? sessions.filter((s) => laneOfHarness(s.harness) === lane) : sessions)

/** A lane as a person names it: the agent kind it belongs to. */
export const laneName = (lane: string) => agentName(({ claude: 'claude-code', copilot: 'github-copilot', agy: 'antigravity' } as Record<string, string>)[lane] ?? lane)

export type LaneTone = 'ok' | 'warn' | 'danger' | 'unknown'

export interface LaneRow {
  lane: string
  name: string
  tone: LaneTone
  /** "62% left of the week · resets in 3 h", or why the allowance cannot be read. */
  line: string
  /** Why the line is soft: the reading is old, or it cannot be taken. */
  note: string | null
  running: number
  needs: number
}

/** "14 min", "3 h" or "2 d" for a span in seconds. */
export function spanOf(seconds: number): string {
  const mins = Math.max(1, Math.round(seconds / 60))
  if (mins < 60) return t('helpers_span_min', { n: mins })
  const hours = Math.round(mins / 60)
  if (hours < 48) return t('helpers_span_hour', { n: hours })
  return t('helpers_span_day', { n: Math.round(hours / 24) })
}

/** The window that limits the lane most: the highest used share that has not already reset. */
function tightest(r: LaneReading): LaneWindow | null {
  const live = r.windows.filter((w) => !w.expired && w.used_percent !== null)
  return live.sort((a, b) => (b.used_percent ?? 0) - (a.used_percent ?? 0))[0] ?? null
}

/** Of one lane's readings (one per computer and account), the one that says the most. */
function pickReading(readings: LaneReading[]): LaneReading | null {
  const known = readings.filter((r) => r.confidence !== 'unknown' && tightest(r))
  const worst = (r: LaneReading) => tightest(r)?.used_percent ?? 0
  const pool = known.length > 0 ? known : readings
  return [...pool].sort((a, b) => worst(b) - worst(a))[0] ?? null
}

function describe(r: LaneReading | null, nowMs: number): Pick<LaneRow, 'tone' | 'line' | 'note'> {
  if (!r) return { tone: 'unknown', line: t('lanes_unread'), note: null }
  const w = tightest(r)
  if (!w) {
    return { tone: 'unknown', line: t('lanes_unread'), note: r.reason ?? null }
  }
  const left = Math.max(0, Math.round(100 - (w.used_percent ?? 0)))
  const resets = w.resets_at ? Math.max(0, (Date.parse(w.resets_at) - nowMs) / 1000) : null
  const head = t('lanes_left', { pct: `${left}%`, window: w.label })
  const line = resets !== null && Number.isFinite(resets) ? `${head} · ${t('lanes_resets', { when: spanOf(resets) })}` : head
  const tone: LaneTone = w.block ? 'danger' : w.warn || w.pace?.status === 'over_pace' || w.pace?.status === 'over_pace_hard' ? 'warn' : 'ok'
  const heading = !w.block && !w.warn && w.pace && w.pace.status !== 'on_pace' ? t('lanes_pace', { pct: `${Math.round(w.pace.projected_percent)}%` }) : null
  const old = r.confidence === 'stale' ? t('lanes_old', { when: spanOf(r.age_seconds) }) : null
  return { tone, line, note: [heading, old].filter(Boolean).join(' · ') || null }
}

const rank = (row: LaneRow) => (row.needs > 0 ? 0 : row.tone === 'danger' ? 1 : row.running > 0 ? 2 : row.tone === 'warn' ? 3 : row.tone === 'ok' ? 4 : 5)

/**
 * One row per lane that has a reading or a helper on it. Lanes with no running helper and no readable
 * allowance are left out (`quiet`), so a long list of agents HQ cannot meter does not bury the ones that matter.
 */
export function laneRows(report: LaneReport | null, sessions: HarnessSession[], nowMs: number = Date.now()): { rows: LaneRow[]; quiet: string[] } {
  const byLane = new Map<string, LaneReading[]>()
  for (const r of report?.enabled ? report.lanes : []) byLane.set(r.lane, [...(byLane.get(r.lane) ?? []), r])
  const counts = new Map<string, { running: number; needs: number }>()
  for (const s of sessions) {
    if (s.archived || s.status !== 'running' || s.reachable === false) continue
    const lane = laneOfHarness(s.harness)
    const c = counts.get(lane) ?? { running: 0, needs: 0 }
    c.running += 1
    if (helperState(s) === 'needs') c.needs += 1
    counts.set(lane, c)
  }
  const names = new Set([...byLane.keys(), ...counts.keys()])
  const rows: LaneRow[] = []
  const quiet: string[] = []
  for (const lane of names) {
    const c = counts.get(lane) ?? { running: 0, needs: 0 }
    const row: LaneRow = { lane, name: laneName(lane), ...describe(pickReading(byLane.get(lane) ?? []), nowMs), ...c }
    if (row.tone === 'unknown' && row.running === 0) quiet.push(row.name)
    else rows.push(row)
  }
  rows.sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
  return { rows, quiet: quiet.sort() }
}

export type LaneNext = { kind: 'needs'; count: number } | { kind: 'low'; names: string[] } | { kind: 'clear' } | null

/** The one thing to do next, in the order it matters: people waiting, then a lane nearly out. */
export function nextStep(rows: LaneRow[]): LaneNext {
  const needs = rows.reduce((n, r) => n + r.needs, 0)
  if (needs > 0) return { kind: 'needs', count: needs }
  const low = rows.filter((r) => r.tone === 'danger').map((r) => r.name)
  if (low.length > 0) return { kind: 'low', names: low }
  return rows.some((r) => r.running > 0) ? { kind: 'clear' } : null
}
