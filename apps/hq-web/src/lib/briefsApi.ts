import { hqJson } from './hqAuth'

/** One line of a brief. `start` is a task the line offers to begin. */
export interface BriefRow {
  key: string
  text: string
  open: string | null
  start: string | null
  /** A one-tap action the row offers besides opening it. Only `park_stale` is known today. */
  act?: string | null
}

export interface BriefGroup {
  section: string
  rows: BriefRow[]
  more: number
}

/** The morning, midday or evening card the server built from this device's own facts (`GET /api/briefs/current`). */
export interface Brief {
  id: string
  slot: 'morning' | 'midday' | 'evening'
  headline: string
  groups: BriefGroup[]
  /** How many rows offer a start. */
  suggestions: number
}

export const BRIEF_QUERY_KEY = ['brief-current'] as const

const SLOTS = new Set(['morning', 'midday', 'evening'])

/** Keeps a well-formed brief; anything else shows nothing. */
export function toBrief(body: unknown): Brief | null {
  const raw = (body as { brief?: unknown } | null)?.brief as
    | { id?: unknown; slot?: unknown; brief?: { headline?: unknown; groups?: unknown; suggestions?: unknown } | null }
    | null
    | undefined
  if (!raw || typeof raw.id !== 'string' || typeof raw.slot !== 'string' || !SLOTS.has(raw.slot)) return null
  const inner = raw.brief
  if (!inner || typeof inner.headline !== 'string' || !inner.headline || !Array.isArray(inner.groups)) return null
  const groups: BriefGroup[] = []
  for (const g of inner.groups as Partial<BriefGroup>[]) {
    if (!g || typeof g.section !== 'string' || !Array.isArray(g.rows)) continue
    const rows = g.rows.filter(
      (r): r is BriefRow => !!r && typeof r.key === 'string' && typeof r.text === 'string' && r.text.length > 0,
    )
    if (rows.length > 0) groups.push({ section: g.section, rows, more: typeof g.more === 'number' ? g.more : 0 })
  }
  if (groups.length === 0) return null
  return {
    id: raw.id,
    slot: raw.slot as Brief['slot'],
    headline: inner.headline,
    groups,
    suggestions: typeof inner.suggestions === 'number' ? inner.suggestions : 0,
  }
}

export async function fetchBrief(): Promise<Brief | null> {
  return toBrief(await hqJson<unknown>('/api/briefs/current'))
}

export type BriefAct = 'ack' | 'skip' | 'snooze' | 'undo'

/** Got it, Skip today, Later today, and Undo of the last of those. */
export async function actOnBrief(id: string, act: BriefAct): Promise<void> {
  await hqJson(`/api/briefs/${encodeURIComponent(id)}/${act}`, 'POST', act === 'snooze' ? {} : undefined)
}

export type KickoffAnswer = { ok: true; prompt: string; ids: string[] } | { ok: false; refused: string }

/** Asks the server to check again that these tasks can start, and for the one sentence the chat sends. */
export async function kickoffBrief(id: string, ids: string[]): Promise<KickoffAnswer> {
  return hqJson<KickoffAnswer>(`/api/briefs/${encodeURIComponent(id)}/kickoff`, 'POST', { ids })
}

/** Puts the in-progress tasks nobody holds back on the to do list. Returns how many moved. */
export async function parkStale(id: string): Promise<number> {
  const out = await hqJson<{ parked?: number }>(`/api/briefs/${encodeURIComponent(id)}/row-act`, 'POST', { act: 'park_stale' })
  return typeof out?.parked === 'number' ? out.parked : 0
}

export type SuggestionChoice = 'defer' | 'dismiss' | 'restore'

export async function chooseForSuggestion(id: string, task: string, action: SuggestionChoice): Promise<void> {
  await hqJson(`/api/briefs/${encodeURIComponent(id)}/suggestion`, 'POST', { task, action })
}

/** Every task a brief offers to start, in order. */
export function offeredTasks(b: Brief): string[] {
  return b.groups.flatMap((g) => g.rows.map((r) => r.start).filter((s): s is string => !!s))
}
