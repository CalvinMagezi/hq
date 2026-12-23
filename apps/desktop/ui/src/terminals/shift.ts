// The Shift report view: what finished, failed, or waited while the person was away.
// Pure parsing, wording, and away-time logic live here so `bun test` covers them without a DOM;
// `drawShift` only paints what those functions produce, using `textContent` for every field from HQ.
import { clock } from './format'
import { t, tn } from '../../../../hq-web/src/strings'
import { icon } from './icons'

/** How long the window must be unattended before coming back opens the Shift report automatically. */
export const AWAY_MS = 30 * 60 * 1000
/** Minimum gap between localStorage writes while the person is actively using the window. */
export const TOUCH_THROTTLE_MS = 60 * 1000
export const LAST_SEEN_KEY = 'hq.shift.last-seen'
export const AWAY_SINCE_KEY = 'hq.shift.away-since'
export const EMPTY_SHIFT_TEXT = t('term_shift_empty')

export interface ShiftDesk {
  sessionId: string
  label: string
  harness: string
  taskDisplayId?: string
  status: string
  endedAt?: string
  waitingSince?: string
}

export interface ShiftReport {
  finished: ShiftDesk[]
  finishedTotal: number
  failed: ShiftDesk[]
  failedTotal: number
  waiting: ShiftDesk[]
  waitingTotal: number
}

export interface HeadlinePart {
  text: string
  accent?: boolean
}

export interface ShiftViewState {
  report: ShiftReport
  spendUsd: number | null
  sinceMs: number
  nowMs: number
  loading?: boolean
  /** HQ could not be read, so nothing is known: an empty report must not claim nothing happened. */
  unread?: boolean
}

export interface ShiftHandlers {
  openDesk(desk: ShiftDesk): void
  answer(): void
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
}

function nonEmpty(v: unknown): string | undefined {
  if (typeof v !== 'string') return undefined
  const s = v.trim()
  return s.length > 0 ? s : undefined
}

function parseDesk(raw: unknown): ShiftDesk | null {
  if (!isRecord(raw)) return null
  const sessionId = nonEmpty(raw.session_id)
  const label = nonEmpty(raw.label)
  if (!sessionId || !label) return null
  return {
    sessionId,
    label,
    harness: nonEmpty(raw.harness) ?? '',
    taskDisplayId: nonEmpty(raw.task_display_id),
    status: nonEmpty(raw.status) ?? '',
    endedAt: nonEmpty(raw.ended_at),
    waitingSince: nonEmpty(raw.waiting_since),
  }
}

function parseDeskList(raw: unknown): ShiftDesk[] {
  if (!Array.isArray(raw)) return []
  const out: ShiftDesk[] = []
  for (const item of raw) {
    const parsed = parseDesk(item)
    if (parsed) out.push(parsed)
  }
  return out
}

function parseTotal(raw: unknown, fallback: number): number {
  if (typeof raw === 'number' && Number.isFinite(raw) && raw >= fallback) {
    return Math.floor(raw)
  }
  return fallback
}

/** Parses HQ's shift briefing JSON defensively. Older HQs without `desks` yield an empty report. */
export function parseShift(raw: unknown): ShiftReport {
  const empty: ShiftReport = { finished: [], finishedTotal: 0, failed: [], failedTotal: 0, waiting: [], waitingTotal: 0 }
  if (!isRecord(raw) || !isRecord(raw.desks)) return empty
  const d = raw.desks
  const finished = parseDeskList(d.finished)
  const failed = parseDeskList(d.failed)
  const waiting = parseDeskList(d.waiting)
  return {
    finished,
    finishedTotal: parseTotal(d.finished_total, finished.length),
    failed,
    failedTotal: parseTotal(d.failed_total, failed.length),
    waiting,
    waitingTotal: parseTotal(d.waiting_total, waiting.length),
  }
}

/** Sums `spent_usd` of the desks in `ids` (the desks in the report): HQ keeps each desk's whole
 * spend, not what it spent in a time window. `null` when nothing is known or it is zero. */
export function parseDeskSpend(raw: unknown, ids: ReadonlySet<string>): number | null {
  if (!isRecord(raw) || !Array.isArray(raw.sessions)) return null
  let total = 0
  let found = false
  for (const item of raw.sessions) {
    if (!isRecord(item) || typeof item.session_id !== 'string' || !ids.has(item.session_id)) continue
    const spent = item.spent_usd
    if (typeof spent !== 'number' || !Number.isFinite(spent) || spent < 0) continue
    total += spent
    found = true
  }
  return found && total > 0 ? total : null
}

/** The session ids a report names, so spend is summed over those desks only. */
export function reportIds(r: ShiftReport): Set<string> {
  return new Set([...r.finished, ...r.failed, ...r.waiting].map((d) => d.sessionId))
}

export function isEmptyShift(r: ShiftReport): boolean {
  return r.finishedTotal === 0 && r.failedTotal === 0 && r.waitingTotal === 0
}

/** Builds the headline in parts so `finished` can take the accent colour without injecting HTML. */
export function headlineParts(r: ShiftReport): HeadlinePart[] {
  const parts: HeadlinePart[] = []
  const pushSep = () => {
    if (parts.length > 0) parts.push({ text: ', ' })
  }
  if (r.finishedTotal > 0) {
    parts.push({ text: `${tn('term_shift_things', r.finishedTotal)} ` })
    parts.push({ text: t('term_shift_finished'), accent: true })
  }
  if (r.failedTotal > 0) {
    pushSep()
    parts.push({ text: t('term_n_failed', { n: r.failedTotal }) })
  }
  if (r.waitingTotal > 0) {
    pushSep()
    parts.push({ text: tn('term_need_you', r.waitingTotal) })
  }
  if (parts.length > 0) parts.push({ text: '.' })
  return parts
}

/** Plain-text headline for tests and screen readers. */
export function headlineText(r: ShiftReport): string {
  return headlineParts(r).map((p) => p.text).join('')
}

/** `18:40 to 08:10`, in 24-hour local time. */
export function formatShiftRange(sinceMs: number, nowMs: number): string {
  return t('term_shift_range', { from: clock(new Date(sinceMs)), to: clock(new Date(nowMs)) })
}

/** `since 07:46` from an RFC 3339 timestamp, or empty if absent or invalid. */
export function formatWaitingSince(iso: string | undefined): string {
  if (!iso) return ''
  const ms = Date.parse(iso)
  if (!Number.isFinite(ms)) return ''
  return t('term_since', { time: clock(new Date(ms)) })
}

/** `These helpers have spent $1.70 in all.`, or empty when spend is unknown. */
export function formatSpend(usd: number | null): string {
  if (usd === null || !Number.isFinite(usd) || usd <= 0) return ''
  return t('term_shift_spend', { usd: usd.toFixed(2) })
}

/** Whether coming back to the window should open the Shift report automatically. */
export function shouldShowShift(lastSeen: number | null, now: number): boolean {
  if (lastSeen === null || !Number.isFinite(lastSeen) || lastSeen <= 0) return false
  if (!Number.isFinite(now)) return false
  return now - lastSeen >= AWAY_MS
}

/** Local midnight at the start of `now`'s day, in epoch milliseconds. */
export function startOfToday(now: number): number {
  const d = new Date(now)
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}

/** The `since` timestamp for a manual open: the stored away time when valid, else start of today. */
export function shiftSince(awaySince: number | null, now: number): number {
  if (awaySince !== null && Number.isFinite(awaySince) && awaySince > 0 && awaySince < now) {
    return awaySince
  }
  return startOfToday(now)
}

export function readTimestamp(storage: Pick<Storage, 'getItem'>, key: string): number | null {
  try {
    const raw = storage.getItem(key)
    if (!raw) return null
    const n = Number(raw)
    return Number.isFinite(n) && n > 0 ? n : null
  } catch {
    return null
  }
}

export function writeTimestamp(storage: Pick<Storage, 'setItem'>, key: string, ms: number): void {
  try {
    storage.setItem(key, String(Math.floor(ms)))
  } catch {
    // Private or full storage must not break focus handling.
  }
}

/** Knows when the person was last at the window, and when coming back to it is worth a report. The whole window
 * counts: an hour in Chat, which covers the terminals, is not an hour away. */
export class AwayWatch {
  private touched = 0
  private since: number | undefined

  constructor(private readonly storage: Pick<Storage, 'getItem' | 'setItem'>, now: number) {
    // A fresh profile's first time away is measured from now.
    if (readTimestamp(storage, LAST_SEEN_KEY) === null) this.leaving(now)
  }

  /** The person is here. Written at most once a minute. */
  seen(now: number): void {
    if (now - this.touched >= TOUCH_THROTTLE_MS) this.leaving(now)
  }

  /** The window lost the person, or may have: the time is kept to the second. */
  leaving(now: number): void {
    this.touched = now
    writeTimestamp(this.storage, LAST_SEEN_KEY, now)
  }

  /** The window has the person back. */
  back(now: number): void {
    const last = readTimestamp(this.storage, LAST_SEEN_KEY)
    this.leaving(now)
    if (last === null || !shouldShowShift(last, now)) return
    this.since = last
    writeTimestamp(this.storage, AWAY_SINCE_KEY, last)
  }

  /** When the person left, once per absence, for a report not shown yet. */
  take(): number | undefined {
    const since = this.since
    this.since = undefined
    return since
  }
}

/** Menu-less shortcut: Shift Cmd Y opens the Shift report. */
export function isShiftKey(e: Pick<KeyboardEvent, 'metaKey' | 'shiftKey' | 'ctrlKey' | 'altKey' | 'code'>): boolean {
  return e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && e.code === 'KeyY'
}

function el<K extends keyof HTMLElementTagNameMap>(doc: Document, tag: K, className = '', text = ''): HTMLElementTagNameMap[K] {
  const node = doc.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  return node
}

function deskCard(doc: Document, kind: 'done' | 'failed' | 'waiting', desk: ShiftDesk, handlers: ShiftHandlers): HTMLElement {
  const card = el(doc, 'div', `shift-card ${kind}`)
  card.setAttribute('role', 'listitem')
  const icoName = kind === 'done' ? 'done' : kind === 'failed' ? 'warning' : 'waiting'
  const icoWrap = el(doc, 'span', `shift-ico ${kind}`)
  icoWrap.append(icon(doc, icoName, 20))

  const meta = el(doc, 'div', 'shift-meta')
  const title = kind === 'waiting' ? t('term_is_waiting', { label: desk.label }) : desk.label
  meta.append(el(doc, 'b', '', title))
  const subText = cardSubline(kind, desk)
  if (subText) meta.append(el(doc, 'span', 'shift-sub', subText))

  const isAnswer = kind === 'waiting'
  const btn = el(doc, 'button', isAnswer ? 'shift-btn primary' : 'shift-btn', isAnswer ? t('term_answer') : t('term_open'))
  btn.type = 'button'
  btn.addEventListener('click', () => (isAnswer ? handlers.answer() : handlers.openDesk(desk)))

  card.append(icoWrap, meta, btn)
  return card
}

function cardSubline(kind: 'done' | 'failed' | 'waiting', desk: ShiftDesk): string {
  if (kind === 'done') {
    return [desk.harness, desk.taskDisplayId].filter(Boolean).join(' · ')
  }
  if (kind === 'failed') {
    return [desk.harness, desk.taskDisplayId, 'ended with an error'].filter(Boolean).join(' · ')
  }
  const since = formatWaitingSince(desk.waitingSince)
  return since || [desk.harness, desk.taskDisplayId].filter(Boolean).join(' · ')
}

/** Paints the Shift report panel inside `root`. */
export function drawShift(doc: Document, root: HTMLElement, state: ShiftViewState, handlers: ShiftHandlers): void {
  const head = el(doc, 'div', 'shift-head')
  const headText = el(doc, 'div', 'shift-head-text')
  headText.append(el(doc, 'b', '', t('away_card_title')), el(doc, 'span', '', formatShiftRange(state.sinceMs, state.nowMs)))
  head.append(headText)

  const body = el(doc, 'div', 'shift-body')
  if (state.loading) {
    body.append(el(doc, 'p', 'shift-empty', t('term_loading')))
    root.replaceChildren(head, body)
    return
  }

  if (state.unread) {
    body.append(el(doc, 'p', 'shift-empty', t('term_shift_unread')))
  } else if (isEmptyShift(state.report)) {
    body.append(el(doc, 'p', 'shift-empty', EMPTY_SHIFT_TEXT))
  } else {
    const h1 = el(doc, 'p', 'shift-headline')
    h1.setAttribute('role', 'status')
    for (const part of headlineParts(state.report)) {
      h1.append(part.accent ? el(doc, 'em', '', part.text) : doc.createTextNode(part.text))
    }
    body.append(h1)

    const cards = el(doc, 'div', 'shift-cards')
    cards.setAttribute('role', 'list')
    for (const desk of state.report.finished) cards.append(deskCard(doc, 'done', desk, handlers))
    for (const desk of state.report.failed) cards.append(deskCard(doc, 'failed', desk, handlers))
    for (const desk of state.report.waiting) cards.append(deskCard(doc, 'waiting', desk, handlers))
    body.append(cards)
  }

  const spendLine = formatSpend(state.spendUsd)
  if (spendLine) body.append(el(doc, 'p', 'shift-foot', spendLine))
  root.replaceChildren(head, body)
}
