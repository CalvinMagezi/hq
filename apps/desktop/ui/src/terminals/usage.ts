// What is left of the allowance of the agent in the focused pane, for the signal bar. The window's
// own terminal host reads the agent's own login on this computer (`agent_usage`); nothing here
// reaches HQ or any other service. Pure parsing, wording and caching so `bun test` covers it; page.ts
// does the drawing. A reading's words are data: drawn with textContent.
import { t } from '../../../../hq-web/src/strings'
import { agentLook } from './agents'

/** The agents the host has a reader for, by the id `agentLook` folds every spelling to. */
const READABLE = new Set(['claude', 'codex', 'copilot', 'antigravity', 'cursor', 'opencode'])

/** The id of an agent whose allowance can be read here, or null: OpenCode, Gemini CLI and the rest show nothing. */
export function readable(kind: string | null | undefined): string | null {
  const id = agentLook(kind).id
  return READABLE.has(id) ? id : null
}

export interface UsageWindow {
  label: string
  kind: string
  used_percent: number | null
  remaining?: string | null
  resets_at?: string | null
}

export interface Reading {
  account?: string | null
  confidence: 'live' | 'stale' | 'unknown'
  reason?: string | null
  windows: UsageWindow[]
}

/** The lines the owner's warn and block settings default to (`quota.warn_percent`, `quota.block_percent`). */
export const WARN_PERCENT = 80
export const BLOCK_PERCENT = 95
/** A chip shows at most this many bars: the two that matter, not a wall of pools. */
const MAX_BARS = 2

/** HQ's own words for a reading's shape; anything not shaped like a reading becomes "unknown". */
export function parseReading(answer: unknown): Reading {
  const a = (answer ?? {}) as Record<string, unknown>
  const windows = Array.isArray(a.windows) ? a.windows : []
  const clean: UsageWindow[] = []
  for (const w of windows as Record<string, unknown>[]) {
    if (typeof w?.label !== 'string' || typeof w?.kind !== 'string') continue
    clean.push({
      label: w.label,
      kind: w.kind,
      used_percent: typeof w.used_percent === 'number' && Number.isFinite(w.used_percent) ? w.used_percent : null,
      remaining: typeof w.remaining === 'string' ? w.remaining : null,
      resets_at: typeof w.resets_at === 'string' ? w.resets_at : null,
    })
  }
  const confidence = a.confidence === 'live' || a.confidence === 'stale' ? a.confidence : 'unknown'
  return {
    account: typeof a.account === 'string' ? a.account : null,
    confidence,
    reason: typeof a.reason === 'string' ? a.reason : null,
    windows: clean,
  }
}

export type Tone = 'ok' | 'warn' | 'danger' | 'unknown'

export interface Bar {
  /** `5h`, `week`, `month`, or the source's own short label. */
  name: string
  /** `42%`, or `reset` for a window that ended after it was read. */
  value: string
  /** How full the gauge is, 0 to 100. */
  pct: number
  tone: Tone
}

export interface Chip {
  /** Who it is about, in a person's words. */
  agent: string
  /** The plan the login is on (`Max`, `Plus`, `Pro`), when the agent's own login says; else null. */
  plan: string | null
  /** What to say beside the name when there is no bar to draw: why not, in a few words. */
  note: string
  bars: Bar[]
  tone: Tone
  /** The full sentence for the hover: every window, when it resets, the plan. */
  title: string
  /** The last ask failed, so the bars are the last good reading. */
  stale: boolean
}

const SHORT: Record<string, string> = { five_hour: '5h', weekly: 'week', monthly: 'month', credits: 'month' }

const toneOf = (pct: number): Tone => (pct >= BLOCK_PERCENT ? 'danger' : pct >= WARN_PERCENT ? 'warn' : 'ok')

/** `2 h 10 min`, `3 d`, `40 min`: a span in seconds. */
export function spanText(secs: number): string {
  const mins = Math.max(1, Math.round(secs / 60))
  if (mins < 60) return t('term_mins', { m: mins })
  const hours = Math.floor(mins / 60)
  if (hours < 48) return mins % 60 === 0 || hours >= 10 ? t('term_hours', { h: hours }) : t('term_hours_mins', { h: hours, m: mins % 60 })
  return `${Math.round(hours / 24)} d`
}

const expired = (w: UsageWindow, nowMs: number): boolean => {
  const at = w.resets_at ? Date.parse(w.resets_at) : NaN
  return Number.isFinite(at) && at <= nowMs
}

/**
 * The windows to draw as bars: the fullest five-hour one and the fullest weekly one (an agent with
 * several pools, like Antigravity, has several of each), then, if the plan has only one of those,
 * whatever else is fullest (a month, or premium requests).
 */
function chosen(windows: UsageWindow[]): UsageWindow[] {
  const known = windows.filter((w) => w.used_percent !== null)
  const fullest = (list: UsageWindow[]) => [...list].sort((a, b) => (b.used_percent ?? 0) - (a.used_percent ?? 0))[0]
  const picks = (['five_hour', 'weekly'] as const).map((k) => fullest(known.filter((w) => w.kind === k))).filter((w): w is UsageWindow => !!w)
  const rest = [...known].filter((w) => !picks.includes(w)).sort((a, b) => (b.used_percent ?? 0) - (a.used_percent ?? 0))
  return [...picks, ...rest].slice(0, MAX_BARS)
}

/** A plan label as the agent's login writes it (`max`, `plus`, `pro_lite`) in a person's words. Copilot's account is a login name, not a plan. */
export function planText(kind: string, account: string | null | undefined): string | null {
  const id = agentLook(kind).id
  const raw = (account ?? '').trim()
  if (!raw || id === 'copilot') return null
  const words = raw.replace(/[_-]+/g, ' ').slice(0, 24)
  return words.charAt(0).toUpperCase() + words.slice(1)
}

function windowSentence(w: UsageWindow, nowMs: number): string {
  const name = w.label
  if (w.used_percent === null) return t('term_usage_not_read', { name, rest: w.remaining ? `, ${w.remaining}` : '' })
  if (expired(w, nowMs)) return t('term_usage_reset', { name })
  const at = w.resets_at ? Date.parse(w.resets_at) : NaN
  const resets = Number.isFinite(at) ? t('term_usage_resets_in', { time: spanText((at - nowMs) / 1000) }) : ''
  return t('term_usage_used', { name, pct: `${Math.round(w.used_percent)}%`, resets })
}

/** What the bar says for one agent's reading. `null` when there is nothing honest to draw. */
export function chipFor(kind: string, reading: Reading, nowMs: number): Chip {
  const agent = agentLook(kind).name
  const plan = planText(kind, reading.account)
  const bars: Bar[] = chosen(reading.windows).map((w) => {
    const name = SHORT[w.kind] ?? w.label.toLowerCase()
    if (expired(w, nowMs)) return { name, value: t('term_usage_reset_word'), pct: 0, tone: 'ok' as Tone }
    const pct = Math.round(w.used_percent ?? 0)
    return { name, value: `${pct}%`, pct: Math.min(100, Math.max(0, pct)), tone: toneOf(pct) }
  })
  if (bars.length === 0) {
    const why = reading.reason ? `: ${reading.reason}` : ''
    const who = reading.account ? t('term_usage_account', { account: reading.account }) : ''
    // A plan with no figure to read (Cursor) is said so; anything else is "not read", and the hover says why.
    const note = plan && reading.confidence === 'unknown' && !reading.windows.length && reading.reason?.toLowerCase().includes('no usage figure') ? t('term_usage_no_figure') : t('term_usage_unread_note')
    return { agent, plan, note, bars: [], tone: 'unknown', title: t('term_usage_unknown', { agent, why, who: who ? `\n${who.trim()}` : '' }), stale: false }
  }
  const order: Tone[] = ['ok', 'warn', 'danger']
  const tone = bars.reduce<Tone>((worst, b) => (order.indexOf(b.tone) > order.indexOf(worst) ? b.tone : worst), 'ok')
  const who = reading.account ? ` (${plan ?? reading.account})` : ''
  const stale = reading.confidence === 'stale'
  const lines = reading.windows.map((w) => windowSentence(w, nowMs))
  if (stale) lines.push(t('term_usage_stale', { why: reading.reason ? `: ${reading.reason}` : '' }))
  return { agent, plan, note: '', bars, tone, title: [t('term_usage_title', { agent, who }), ...lines].join('\n'), stale }
}

interface Entry {
  at: number
  kind: string
  reading: Reading
}

/** A reading is asked for again after this long. The host keeps its own for a minute on top. */
export const FRESH_MS = 2 * 60_000
/** After a failed ask the window waits longer, so a broken reader is not hammered. */
export const RETRY_MS = 5 * 60_000

/**
 * Remembers one reading per agent and decides when to ask again. One ask at a time; a failure is
 * kept as an unknown reading with its reason, never as zero.
 */
export class UsageWatch {
  private entries = new Map<string, Entry & { failed: boolean }>()
  private inflight = new Set<string>()

  constructor(
    private ask: (kind: string) => Promise<unknown>,
    private explain: (e: unknown) => string,
    private now: () => number = Date.now,
  ) {}

  /** What is known for this agent now, or null before the first answer. */
  current(kind: string | null | undefined): Reading | null {
    const id = readable(kind)
    return id ? (this.entries.get(id)?.reading ?? null) : null
  }

  /** Asks the host when the last answer is old. Resolves true when a new answer arrived. */
  async refresh(kind: string | null | undefined): Promise<boolean> {
    const id = readable(kind)
    if (!id || this.inflight.has(id)) return false
    const have = this.entries.get(id)
    if (have && this.now() - have.at < (have.failed ? RETRY_MS : FRESH_MS)) return false
    this.inflight.add(id)
    try {
      const reading = parseReading(await this.ask(kind as string))
      this.entries.set(id, { at: this.now(), kind: id, reading, failed: false })
    } catch (e) {
      const old = have?.reading
      // A failed ask keeps the last good windows, marked stale, rather than showing nothing or zero.
      const reading: Reading = old && old.windows.length > 0 ? { ...old, confidence: 'stale', reason: this.explain(e) } : { windows: [], confidence: 'unknown', reason: this.explain(e) }
      this.entries.set(id, { at: this.now(), kind: id, reading, failed: true })
    } finally {
      this.inflight.delete(id)
    }
    return true
  }
}
