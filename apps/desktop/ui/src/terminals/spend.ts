// What each desk HQ started has spent, read from HQ through the window's read-only channel. Pure
// parsing and wording here so `bun test` covers it; page.ts does the reading.

import { t } from '../../../../hq-web/src/strings'

/** One desk's spend as `GET /api/harness-sessions/spend` reports it. */
export interface DeskSpend {
  spent: number
  cap: number | null
  paused: boolean
}

/** Spend below this is not worth a label: a desk that has barely started says nothing. */
const SHOWN_FROM_USD = 0.01

/** Desk spend by session id; anything not shaped like the route's answer is skipped. */
export function spendBySession(answer: unknown): Map<string, DeskSpend> {
  const out = new Map<string, DeskSpend>()
  const rows = (answer as { sessions?: unknown } | null)?.sessions
  if (!Array.isArray(rows)) return out
  for (const r of rows) {
    if (typeof r?.session_id !== 'string' || typeof r?.spent_usd !== 'number') continue
    out.set(r.session_id, { spent: r.spent_usd, cap: typeof r.cap_usd === 'number' ? r.cap_usd : null, paused: r.paused === true })
  }
  return out
}

/** `$1.20`, `$1.20 of $5`, or `$5 cap reached`; empty when there is nothing worth saying. */
export function spendLabel(s: DeskSpend | undefined): string {
  if (!s) return ''
  const money = (usd: number) => `$${usd.toFixed(2).replace(/\.00$/, '')}`
  if (s.paused && s.cap !== null) return t('term_cap_reached', { money: money(s.cap) })
  if (s.spent < SHOWN_FROM_USD) return ''
  return s.cap === null ? money(s.spent) : t('term_x_of_y', { done: money(s.spent), total: money(s.cap) })
}
