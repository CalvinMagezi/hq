// The Topics wire (docs/TOPICS_CONTRACT.md), read defensively: an unknown field is ignored, an unknown item kind
// is skipped, and a malformed item never takes the list down. Messages keep the flat chat's shape (`ApiMessage`).

import { hqJson, HqHttpError } from './hqAuth'
import { newClientId } from './outbox'
import { toThreadMessage, type ApiMessage } from './threadApi'
import type { ThreadMessage } from '~/store/threadStore'
import { parseRef, type TopicRef } from './topicRef'

export { parseRef, type TopicRef }

export interface TopicsConfig {
  contract: number
  enabled: boolean
  foldAfterMinutes: number
  settleAfterDays: number
}

export interface Topic extends TopicRef {
  state: 'open' | 'settled'
  keptOpen: boolean
  initiativeId?: string
  createdAt: string
  lastActivityAt: string
  settledAt?: string
  messageCount: number
  folded: boolean
  needsOwner: boolean
  running: boolean
  /** The topic's own chat, when it has one (contract section 11). */
  chat?: TopicChat
  /** One line of where it stands, as HQ last wrote it; absent until it has, and from a server that does not send it. */
  line?: string
  /** What is still blocked or in review, from HQ's own task list: the task to name and how many there are. */
  openWork?: { title: string; status: string; count: number }
}

/** A topic's own chat: an ordinary thread whose replies run beside the main chat's. */
export interface TopicChat {
  threadId: string
  running: boolean
  needsOwner: boolean
  /** HQ has written in it since the owner last had it on screen, on any device. */
  unread: boolean
  lastReplyAt?: string
}

export interface TopicDetail {
  topic: Topic
  stretches: number
  tasks: { id: string; displayId: string; title: string; status: string; needsOwner?: boolean; waitingOn?: string }[]
  sessions: { id: string; name: string; state: string }[]
  pullRequests: string[]
  related: { topic: TopicRef; kind: string; score: number }[]
  /** One paragraph of where the topic stands; absent before R4. */
  summary?: string
  /** The first notes of the topic (Vault V3); absent from a server without them. */
  notes?: TopicNotes
  /** Vault folders bound to the topic, sorted; empty from a server without them. */
  folders: string[]
  /** Ready messages for its chat; absent when HQ offers none. */
  starters?: TopicStarters
}

/** What the owner may want to say next. They stand only while `after` is still the chat's newest message; absent, the chat was empty. */
export interface TopicStarters {
  items: string[]
  after?: string
}

/** How a note is in a topic. A note in by several ways shows its strongest: owner, then task, then folder. */
export type NoteSource = 'task' | 'folder' | 'owner'

export interface TopicNote {
  path: string
  title: string
  mtime: string
  source: NoteSource
}

export interface TopicNotes {
  items: TopicNote[]
  total: number
  /** The server's note index has not finished its first pass: some notes may be missing, fetch again later. */
  partial: boolean
}

export type TopicItem =
  | { kind: 'message'; itemId: string; message: ThreadMessage; topic?: TopicRef }
  | {
      kind: 'card'
      itemId: string
      topic: TopicRef
      foldId: string
      count: number
      firstMessageId: string
      lastMessageId: string
      stretches: number
      line?: string
      needsOwner: boolean
      running: boolean
      foldedAt: string
      lastActivityAt: string
      /** When the stretch began. Not in contract version 1, so absent today: the card then shows only when it ended. */
      firstAt?: string
      /** The event that undoes the fold that made this card. Not in contract version 1, so absent today: the fold line then has no Undo. */
      undoEvent?: number
    }
  | { kind: 'marker'; itemId: string; topic: TopicRef; foldId: string; count: number; firstMessageId: string; lastMessageId: string; at: string }
  | { kind: 'tag_header'; itemId: string; topic: TopicRef; at: string }
  | { kind: 'group'; itemId: string; count: number; topics: TopicRef[]; foldIds: string[]; firstAt: string; lastAt: string }

export type CardItem = Extract<TopicItem, { kind: 'card' }>
export type MarkerItem = Extract<TopicItem, { kind: 'marker' }>
export type GroupItem = Extract<TopicItem, { kind: 'group' }>
export type HeaderItem = Extract<TopicItem, { kind: 'tag_header' }>

export interface TopicsView {
  view: 'topics' | 'flat'
  rev: number
  items: TopicItem[]
  /** Pass as `before` for the next older page; null at the start. */
  older: string | null
  /** Pass as `after` for the next newer page; null at the newest item. */
  newer: string | null
}

export type Target = { topic: { id: string } } | { new: { name: string } } | 'loose'

export interface ActionResult {
  rev: number
  undoEvent?: number
  topics: Topic[]
  foldId?: string
}

const obj = (v: unknown): Record<string, unknown> | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null)
const str = (v: unknown): string | undefined => (typeof v === 'string' && v !== '' ? v : undefined)
const num = (v: unknown, fallback = 0): number => (typeof v === 'number' && Number.isFinite(v) ? v : fallback)

export function parseChat(raw: unknown): TopicChat | undefined {
  const r = obj(raw)
  const threadId = str(r?.thread_id)
  if (!r || !threadId) return undefined
  return { threadId, running: r.running === true, needsOwner: r.needs_owner === true, unread: r.unread === true, lastReplyAt: str(r.last_reply_at) }
}

function parseOpenWork(raw: unknown): Topic['openWork'] {
  const r = obj(raw)
  const title = str(r?.title)
  return r && title ? { title, status: str(r.status) ?? '', count: num(r.count) } : undefined
}

export function parseTopic(raw: unknown): Topic | null {
  const r = obj(raw)
  const ref = parseRef(raw)
  if (!r || !ref) return null
  return {
    ...ref,
    state: r.state === 'settled' ? 'settled' : 'open',
    keptOpen: r.kept_open === true,
    initiativeId: str(r.initiative_id),
    createdAt: str(r.created_at) ?? '',
    lastActivityAt: str(r.last_activity_at) ?? '',
    settledAt: str(r.settled_at),
    messageCount: num(r.message_count),
    folded: r.folded === true,
    needsOwner: r.needs_owner === true,
    running: r.running === true,
    chat: parseChat(r.chat),
    line: str(r.line),
    openWork: parseOpenWork(r.open_work),
  }
}

const refs = (raw: unknown): TopicRef[] => (Array.isArray(raw) ? raw.flatMap((x) => parseRef(x) ?? []) : [])

/** One item of the mixed list, or null for a kind this app does not know or an item missing what it needs. */
export function parseItem(raw: unknown): TopicItem | null {
  const r = obj(raw)
  const itemId = str(r?.item_id)
  if (!r || !itemId) return null
  switch (r.kind) {
    case 'message': {
      const m = obj(r.message)
      if (!m || !str(m.message_id)) return null
      return { kind: 'message', itemId, message: toThreadMessage(m as unknown as ApiMessage), topic: parseRef(r.topic) ?? undefined }
    }
    case 'card': {
      const topic = parseRef(r.topic)
      const foldId = str(r.fold_id)
      if (!topic || !foldId) return null
      return {
        kind: 'card',
        itemId,
        topic,
        foldId,
        count: num(r.count),
        firstMessageId: str(r.first_message_id) ?? '',
        lastMessageId: str(r.last_message_id) ?? '',
        stretches: num(r.stretches),
        line: str(r.line),
        needsOwner: r.needs_owner === true,
        running: r.running === true,
        foldedAt: str(r.folded_at) ?? '',
        lastActivityAt: str(r.last_activity_at) ?? '',
        firstAt: str(r.first_at),
        undoEvent: typeof r.undo_event === 'number' ? r.undo_event : undefined,
      }
    }
    case 'marker': {
      const topic = parseRef(r.topic)
      const foldId = str(r.fold_id)
      if (!topic || !foldId) return null
      return { kind: 'marker', itemId, topic, foldId, count: num(r.count), firstMessageId: str(r.first_message_id) ?? '', lastMessageId: str(r.last_message_id) ?? '', at: str(r.at) ?? '' }
    }
    case 'tag_header': {
      const topic = parseRef(r.topic)
      return topic ? { kind: 'tag_header', itemId, topic, at: str(r.at) ?? '' } : null
    }
    case 'group': {
      const topics = refs(r.topics)
      if (topics.length === 0) return null
      const foldIds = Array.isArray(r.fold_ids) ? r.fold_ids.filter((x): x is string => typeof x === 'string') : []
      return { kind: 'group', itemId, count: num(r.count, topics.length), topics, foldIds, firstAt: str(r.first_at) ?? '', lastAt: str(r.last_at) ?? '' }
    }
    default:
      return null
  }
}

export function parseView(raw: unknown): TopicsView | null {
  const r = obj(raw)
  if (!r || !Array.isArray(r.items)) return null
  return {
    view: r.view === 'topics' ? 'topics' : 'flat',
    rev: num(r.rev),
    items: r.items.flatMap((i) => parseItem(i) ?? []),
    older: str(r.older) ?? null,
    newer: str(r.newer) ?? null,
  }
}

export function parseConfig(raw: unknown): TopicsConfig | null {
  const r = obj(raw)
  if (!r || typeof r.enabled !== 'boolean') return null
  return { contract: num(r.contract, 1), enabled: r.enabled, foldAfterMinutes: num(r.fold_after_minutes, 60), settleAfterDays: num(r.settle_after_days, 7) }
}

export function parseDetail(raw: unknown): TopicDetail | null {
  const r = obj(raw)
  const parsed = parseTopic(r?.topic)
  if (!r || !parsed) return null
  // A topic's page carries its chat beside the topic, the list carries it inside each row.
  const topic = { ...parsed, chat: parseChat(r.chat) }
  const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.flatMap((x): Record<string, unknown>[] => { const o = obj(x); return o ? [o] : [] }) : [])
  return {
    topic,
    stretches: num(r.stretches),
    tasks: list(r.tasks).map((x) => ({ id: str(x.id) ?? '', displayId: str(x.display_id) ?? '', title: str(x.title) ?? '', status: str(x.status) ?? '', needsOwner: x.needs_owner === true, waitingOn: str(x.waiting_on) })),
    sessions: list(r.sessions).map((x) => ({ id: str(x.id) ?? '', name: str(x.name) ?? '', state: str(x.state) ?? '' })),
    pullRequests: Array.isArray(r.pull_requests) ? r.pull_requests.filter((x): x is string => typeof x === 'string') : [],
    related: list(r.related).flatMap((x) => {
      const topic = parseRef(x.topic)
      return topic ? [{ topic, kind: str(x.kind) ?? '', score: num(x.score) }] : []
    }),
    summary: str(r.summary),
    notes: parseNotes(r.notes) ?? undefined,
    folders: Array.isArray(r.folders) ? r.folders.filter((x): x is string => typeof x === 'string') : [],
    starters: parseStarters(r.starters),
  }
}

function parseStarters(raw: unknown): TopicStarters | undefined {
  const r = obj(raw)
  const items = Array.isArray(r?.items) ? r.items.filter((x): x is string => typeof x === 'string' && x.trim() !== '') : []
  return items.length > 0 ? { items, after: str(r?.after) } : undefined
}

/** The ready messages to show over the box: none once anything was said after HQ chose them. */
export function startersNow(starters: TopicStarters | undefined, newest: string | undefined): string[] {
  return starters && starters.after === newest ? starters.items : []
}

export function parseNotes(raw: unknown): TopicNotes | null {
  const r = obj(raw)
  if (!r || !Array.isArray(r.items)) return null
  const items = r.items.flatMap((x): TopicNote[] => {
    const n = obj(x)
    const path = str(n?.path)
    if (!n || !path) return []
    const source: NoteSource = n.source === 'owner' || n.source === 'task' ? n.source : 'folder'
    return [{ path, title: str(n.title) ?? '', mtime: str(n.mtime) ?? '', source }]
  })
  return { items, total: num(r.total, items.length), partial: r.partial === true }
}

export function parseAction(raw: unknown): ActionResult | null {
  const r = obj(raw)
  if (!r || r.ok !== true) return null
  return {
    rev: num(r.rev),
    undoEvent: typeof r.undo_event === 'number' ? r.undo_event : undefined,
    topics: Array.isArray(r.topics) ? r.topics.flatMap((t) => parseTopic(t) ?? []) : [],
    foldId: str(r.fold_id),
  }
}

export interface PageArgs {
  limit?: number
  before?: string | null
  after?: string | null
  around?: string
}

function pageQuery(a: PageArgs, extra: Record<string, string> = {}): string {
  const q = new URLSearchParams(extra)
  q.set('limit', String(a.limit ?? 40))
  if (a.before) q.set('before', a.before)
  else if (a.after) q.set('after', a.after)
  else if (a.around) q.set('around', a.around)
  return q.toString()
}

const enc = encodeURIComponent
const post = <T>(url: string, body: Record<string, unknown>, parse: (raw: unknown) => T | null): Promise<T> =>
  hqJson<unknown>(url, 'POST', { ...body, client_op_id: newClientId().slice(0, 64) }).then((raw) => {
    const out = parse(raw)
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  })

/** The server said the route is not there: an old server. */
export const isOldServer = (err: unknown): boolean => err instanceof HqHttpError && err.status === 404

export const topicsApi = {
  /** Asked once per connection. Null means an old server (404): no topic UI at all. */
  config: async (): Promise<TopicsConfig | null> => {
    try {
      return parseConfig(await hqJson<unknown>('/api/topics/config'))
    } catch (err) {
      if (isOldServer(err)) return null
      throw err
    }
  },
  setEnabled: async (enabled: boolean): Promise<TopicsConfig> => {
    const out = parseConfig(await hqJson<unknown>('/api/topics/config', 'PUT', { enabled }))
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  },

  /** The main chat as cards, markers and messages, paged by visible items. */
  view: async (threadId: string, args: PageArgs = {}): Promise<TopicsView> => {
    const out = parseView(await hqJson<unknown>(`/api/threads/${enc(threadId)}/messages?${pageQuery(args, { view: 'topics' })}`))
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  },

  /** A topic's own messages across all its stretches, oldest first. */
  messages: async (topicId: string, args: PageArgs = {}): Promise<TopicsView> => {
    const out = parseView(await hqJson<unknown>(`/api/topics/${enc(topicId)}/messages?${pageQuery(args)}`))
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  },

  detail: async (topicId: string): Promise<TopicDetail> => {
    const out = parseDetail(await hqJson<unknown>(`/api/topics/${enc(topicId)}`))
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  },

  /** The Topics page, and pickers (merge, move, fold into). Each topic comes with its chat when it has one. */
  list: async (opts: { state?: 'open' | 'settled' | 'all'; q?: string; limit?: number } = {}): Promise<Topic[]> => {
    const q = new URLSearchParams({ state: opts.state ?? 'all', limit: String(opts.limit ?? 50) })
    if (opts.q) q.set('q', opts.q)
    const raw = obj(await hqJson<unknown>(`/api/topics?${q.toString()}`))
    return Array.isArray(raw?.topics) ? raw.topics.flatMap((t) => parseTopic(t) ?? []) : []
  },

  /** The topic's chat, made on first use. */
  openChat: async (topicId: string): Promise<string> => {
    const r = obj(await hqJson<unknown>(`/api/topics/${enc(topicId)}/chat`, 'POST'))
    const threadId = str(r?.thread_id)
    if (!threadId) throw new HqHttpError('bad_answer', 502)
    return threadId
  },

  /** The owner's answer to a topic HQ offered under a reply. HQ sends the words it saved, not ours; the topic they went to comes back. */
  answerCard: async (messageId: string, index: number, take: boolean): Promise<TopicRef | undefined> => {
    const r = obj(await hqJson<unknown>(`/api/topics/cards/${enc(messageId)}`, 'POST', { index, take }))
    return parseRef(r?.topic) ?? undefined
  },

  /** What to open for a deep link to one message. */
  locate: async (messageId: string): Promise<{ topic?: TopicRef; foldId?: string; settled: boolean }> => {
    const r = obj(await hqJson<unknown>(`/api/topics/locate?message_id=${enc(messageId)}`))
    return { topic: parseRef(r?.topic) ?? undefined, foldId: str(r?.fold_id), settled: r?.settled === true }
  },

  fold: (messageIds: string[], into: Target) => post('/api/topics/fold', { message_ids: messageIds, into }, parseAction),
  rename: (id: string, name: string) => post(`/api/topics/${enc(id)}/rename`, { name }, parseAction),
  merge: (id: string, into: string) => post(`/api/topics/${enc(id)}/merge`, { into }, parseAction),
  move: (id: string, messageIds: string[], to: Target) => post(`/api/topics/${enc(id)}/move`, { message_ids: messageIds, to }, parseAction),
  keepOpen: (id: string, keptOpen: boolean) => post(`/api/topics/${enc(id)}/keep-open`, { kept_open: keptOpen }, parseAction),
  remove: (id: string) => post(`/api/topics/${enc(id)}/remove`, {}, parseAction),
  bringBack: (id: string) => post(`/api/topics/${enc(id)}/bring-back`, {}, parseAction),
  undo: (eventId: number) => post(`/api/topics/events/${eventId}/undo`, {}, parseAction),

  /** One page of a topic's notes, newest first. */
  notes: async (topicId: string, args: { limit?: number; offset?: number } = {}): Promise<TopicNotes> => {
    const q = new URLSearchParams({ limit: String(args.limit ?? 50), offset: String(args.offset ?? 0) })
    const out = parseNotes(await hqJson<unknown>(`/api/topics/${enc(topicId)}/notes?${q.toString()}`))
    if (!out) throw new HqHttpError('bad_answer', 502)
    return out
  },
  addNote: (id: string, path: string) => post(`/api/topics/${enc(id)}/notes/add`, { path }, parseAction),
  removeNote: (id: string, path: string) => post(`/api/topics/${enc(id)}/notes/remove`, { path }, parseAction),
  bindFolder: (id: string, path: string) => post(`/api/topics/${enc(id)}/folders/bind`, { path }, parseAction),
  unbindFolder: (id: string, path: string) => post(`/api/topics/${enc(id)}/folders/unbind`, { path }, parseAction),
  /** An empty topic, to give a folder or a few notes a subject. Owner only. */
  create: (name: string) => post('/api/topics', { name }, parseAction),

  /** Ahead of an edit in the main chat: how many later messages belong to topics. */
  editImpact: async (threadId: string, fromMessageId: string): Promise<{ messages: number; topics: TopicRef[] }> => {
    const r = obj(await hqJson<unknown>(`/api/threads/${enc(threadId)}/edit-impact?from=${enc(fromMessageId)}`))
    return { messages: num(r?.messages), topics: refs(r?.topics) }
  },
}

/** The error code of a failed action, for the words under it. */
export function errorCode(err: unknown): string {
  return err instanceof HqHttpError ? err.message : 'unknown'
}
