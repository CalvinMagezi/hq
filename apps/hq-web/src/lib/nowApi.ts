import { hqJson } from './hqAuth'

/** One thing HQ says while the chat is idle (`GET /api/suggestions/now`), chosen on this HQ from what is pending. */
export interface NowSuggestion {
  key: string
  kind: string
  /** What the pill says. */
  label: string
  /** The request a tap sends. */
  prompt: string
  /** Why it is here, for a hover or a long press. */
  why: string
}

export type NowAnswer = 'tapped' | 'dismissed' | 'done'

export const NOW_QUERY_KEY = ['now-suggestions'] as const

/** An open matter is the one kind that can be finished from here; a due task is finished in Tasks. */
export const NOW_MATTER_KIND = 'now_matter'

const MAX_SHOWN = 2

/** Keeps the well-formed suggestions; anything else is dropped so a bad row shows nothing. */
export function toNow(body: unknown): NowSuggestion[] {
  const list = (body as { suggestions?: unknown } | null)?.suggestions
  if (!Array.isArray(list)) return []
  const out: NowSuggestion[] = []
  for (const raw of list) {
    const s = raw as Partial<NowSuggestion> | null
    if (!s || typeof s.key !== 'string' || typeof s.kind !== 'string') continue
    if (typeof s.label !== 'string' || typeof s.prompt !== 'string' || !s.key || !s.label || !s.prompt) continue
    out.push({ key: s.key, kind: s.kind, label: s.label, prompt: s.prompt, why: typeof s.why === 'string' ? s.why : '' })
    if (out.length === MAX_SHOWN) break
  }
  return out
}

export async function fetchNow(): Promise<NowSuggestion[]> {
  return toNow(await hqJson<unknown>('/api/suggestions/now'))
}

/** Records what the person did, on this HQ only. A failure is not shown: the suggestion is gone from the screen either way. */
export async function answerNow(s: NowSuggestion, answer: NowAnswer): Promise<void> {
  await hqJson('/api/suggestions/now/answer', 'POST', { key: s.key, kind: s.kind, answer })
}
