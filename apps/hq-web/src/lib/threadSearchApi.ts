import { hqJson } from './hqAuth'
import { toThreadMessage, type ApiMessage } from './threadApi'
import type { ThreadMessage } from '~/store/threadStore'

/** Who said it: the filters read "from me" and "from HQ". */
export type SearchFrom = 'user' | 'assistant'

interface ApiMessageHit {
  message_id: string
  thread_id: string
  role: string
  content: string
  created_at: string
  thread_title: string
  /** The summary block that now stands for this message in HQ's view, once it has been folded. */
  folded_into?: string
}

interface ApiMatterHit {
  fold_ref: string
  thread_id: string
  thread_title: string
  message_count: number
  summary: string
}

export interface MessageHit {
  messageId: string
  threadId: string
  threadTitle: string
  role: 'user' | 'assistant'
  content: string
  createdAt: number
}

export interface MatterHit {
  ref: string
  threadId: string
  threadTitle: string
  messageCount: number
  summary: string
}

export interface ThreadSearchResult {
  matters: MatterHit[]
  messages: MessageHit[]
  /** Private chats were left out: the app is locked, or no PIN is set. */
  privateHidden: boolean
}

export interface MessageWindow {
  messages: ThreadMessage[]
  hasOlder: boolean
  hasNewer: boolean
}

/** Characters of a message shown before its first match in a result row. */
const LEAD_CHARS = 24

/** A search shorter than this is the chat list's own title filter; the server is not asked. */
export const MIN_SEARCH_CHARS = 2

export function toMessageHit(h: ApiMessageHit): MessageHit {
  return {
    messageId: h.message_id,
    threadId: h.thread_id,
    threadTitle: h.thread_title,
    role: h.role === 'user' ? 'user' : 'assistant',
    content: h.content,
    createdAt: new Date(h.created_at).getTime(),
  }
}

export function toMatterHit(h: ApiMatterHit): MatterHit {
  return { ref: h.fold_ref, threadId: h.thread_id, threadTitle: h.thread_title, messageCount: h.message_count, summary: h.summary }
}

/** Messages and summaries that match, across every chat. `from` keeps one side of the conversation. */
export type SearchHas = 'files' | 'links'

/** How far back a search reaches: days, or all time. */
export type SearchPeriod = 'any' | 'day' | 'week' | 'month'

const PERIOD_DAYS: Record<Exclude<SearchPeriod, 'any'>, number> = { day: 1, week: 7, month: 30 }

/** The instant a period starts, as the server reads it; `undefined` for all time. */
export function periodStart(period: SearchPeriod, now: number = Date.now()): string | undefined {
  if (period === 'any') return undefined
  return new Date(now - PERIOD_DAYS[period] * 86_400_000).toISOString()
}

export interface SearchOptions {
  from?: SearchFrom
  has?: SearchHas
  period?: SearchPeriod
}

export async function searchThreads(query: string, options: SearchOptions = {}): Promise<ThreadSearchResult> {
  const params = new URLSearchParams({ q: query.trim() })
  if (options.from) params.set('from', options.from)
  if (options.has) params.set('has', options.has)
  const after = periodStart(options.period ?? 'any')
  if (after) params.set('after', after)
  const res = await hqJson<{ matters: ApiMatterHit[]; messages: ApiMessageHit[]; private_hidden?: boolean }>(`/api/threads/search?${params}`)
  return { matters: res.matters.map(toMatterHit), messages: res.messages.map(toMessageHit), privateHidden: res.private_hidden === true }
}

interface ApiWindow {
  messages: ApiMessage[]
  has_older: boolean
  has_newer: boolean
}

/** The stretch of a chat around one message. Rejects when the message is gone (a stale result). */
export async function getMessageWindow(threadId: string, messageId: string, span = 8): Promise<MessageWindow> {
  const params = new URLSearchParams({ message: messageId, before: String(span), after: String(span) })
  const res = await hqJson<ApiWindow>(`/api/threads/${encodeURIComponent(threadId)}/window?${params}`)
  return { messages: res.messages.map(toThreadMessage), hasOlder: res.has_older, hasNewer: res.has_newer }
}

/** The search words with every match wrapped, so a result can show where it matched. */
export function highlightParts(text: string, query: string): { text: string; match: boolean }[] {
  const words = [...new Set(query.toLowerCase().split(/\s+/).filter((w) => w.length >= 2))]
  if (words.length === 0 || !text) return [{ text, match: false }]
  const escaped = words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  const re = new RegExp(`(${escaped.join('|')})`, 'gi')
  return text
    .split(re)
    .filter((p) => p !== '')
    .map((p) => ({ text: p, match: words.includes(p.toLowerCase()) }))
}

/** About `max` characters of `text` centred on the first match, with ellipses where it was cut. */
export function snippetAround(text: string, query: string, max = 160): string {
  const flat = text.replace(/\s+/g, ' ').trim()
  if (flat.length <= max) return flat
  const words = query.toLowerCase().split(/\s+/).filter((w) => w.length >= 2)
  const at = Math.min(...words.map((w) => flat.toLowerCase().indexOf(w)).filter((i) => i >= 0), flat.length)
  // Only a little context before the match: the row clips, and the match is what the eye looks for.
  const start = at === flat.length ? 0 : Math.max(0, at - LEAD_CHARS)
  const end = Math.min(flat.length, start + max)
  return `${start > 0 ? '…' : ''}${flat.slice(start, end)}${end < flat.length ? '…' : ''}`
}
