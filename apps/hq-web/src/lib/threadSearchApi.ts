import { hqJson } from './hqAuth'
import { toThreadMessage, type ApiMessage } from './threadApi'
import type { ThreadMessage } from '~/store/threadStore'
import { parseRef, parseTopic, type Topic, type TopicRef } from './topicsApi'

/** Who said it: the filters read "from me" and "from HQ". */
export type SearchFrom = 'user' | 'assistant'

/** A run of a result's text, marked when it is a word the search matched. The server makes these. */
export interface SnippetPart {
  text: string
  match: boolean
}

interface ApiMessageHit {
  message_id: string
  thread_id: string
  role: string
  /** About 160 characters near the first match; the whole message is never sent. */
  snippet: SnippetPart[]
  created_at: string
  thread_title: string
  /** In the main thread (opens in the one chat) rather than an earlier chat (opens read-only). */
  in_main?: boolean
  /** Where it was written: web, android, telegram... */
  recorded_via?: string
  /** The summary block that now stands for this message in HQ's view, once it has been folded. */
  folded_into?: string
  /** The topic the message belongs to (Topics R3). Absent on an older server and for a loose message. */
  topic?: unknown
}

interface ApiMatterHit {
  fold_ref: string
  thread_id: string
  thread_title: string
  in_main?: boolean
  message_count: number
  snippet: SnippetPart[]
}

export interface MessageHit {
  messageId: string
  threadId: string
  threadTitle: string
  role: 'user' | 'assistant'
  snippet: SnippetPart[]
  createdAt: number
  inMain: boolean
  recordedVia: string
  topic?: TopicRef
}

export interface MatterHit {
  ref: string
  threadId: string
  threadTitle: string
  messageCount: number
  snippet: SnippetPart[]
}

export interface ThreadSearchResult {
  matters: MatterHit[]
  messages: MessageHit[]
  /** No message held every word, so the messages hold some of them. */
  partial: boolean
  /** Private chats were left out: the app is locked, or no PIN is set. */
  privateHidden: boolean
  /** Topics that match, beside the matters (Topics R3). Empty on an older server. */
  topics: Topic[]
}

export interface MessageWindow {
  messages: ThreadMessage[]
  hasOlder: boolean
  hasNewer: boolean
}

/** A search shorter than this is the chat list's own title filter; the server is not asked. */
export const MIN_SEARCH_CHARS = 2

export function toMessageHit(h: ApiMessageHit): MessageHit {
  return {
    messageId: h.message_id,
    threadId: h.thread_id,
    threadTitle: h.thread_title,
    role: h.role === 'user' ? 'user' : 'assistant',
    snippet: h.snippet,
    createdAt: new Date(h.created_at).getTime(),
    inMain: h.in_main === true,
    recordedVia: h.recorded_via ?? '',
    topic: parseRef(h.topic) ?? undefined,
  }
}

export function toMatterHit(h: ApiMatterHit): MatterHit {
  return { ref: h.fold_ref, threadId: h.thread_id, threadTitle: h.thread_title, messageCount: h.message_count, snippet: h.snippet }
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
  /** Keep one topic's messages (its id): the `topic=` filter of Topics R3. */
  topic?: string
  /** Keep only messages that are in some topic, for the Topics page. */
  inTopics?: boolean
}

export async function searchThreads(query: string, options: SearchOptions = {}): Promise<ThreadSearchResult> {
  const params = new URLSearchParams({ q: query.trim() })
  if (options.from) params.set('from', options.from)
  if (options.has) params.set('has', options.has)
  if (options.topic) params.set('topic', options.topic)
  if (options.inTopics) params.set('in_topics', '1')
  const after = periodStart(options.period ?? 'any')
  if (after) params.set('after', after)
  const res = await hqJson<{ matters: ApiMatterHit[]; messages: ApiMessageHit[]; partial?: boolean; private_hidden?: boolean; topics?: unknown[] }>(`/api/threads/search?${params}`)
  return { matters: res.matters.map(toMatterHit), messages: res.messages.map(toMessageHit), partial: res.partial === true, privateHidden: res.private_hidden === true, topics: (res.topics ?? []).flatMap((x) => parseTopic(x) ?? []) }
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
