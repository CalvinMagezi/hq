import { toStepWords } from './stepText'
import { toReportsOn, toTopicCards } from './topicCards'
import { toStreamMark } from './streams'
import { toChangedNotes } from './turnUndo'
import { hqJson } from './hqAuth'
import { useThreadStore, type NextStep, type Thread, type ThreadMessage, type ToolStep } from '~/store/threadStore'
import { splitAttachments } from './chatUploads'
import type { DriverMeta } from './sessionsApi'
import { parseStepCredits } from './stepCredits'
import { toOffer, type ApiOffer } from './offersApi'
import { toReplyFiles } from './replyFiles'
import { toAdviceList } from './advice'
import { toNotice, toWorkStamp } from './workStamp'
import { parseRef, type TopicRef } from './topicRef'
import { toSettingsCards } from './settingsCards'

/** A list preview without the attachment marker; a files-only message reads as its file count. */
function cleanPreview(preview: string | undefined): string | undefined {
  if (!preview) return preview
  const { text, attachments } = splitAttachments(preview)
  if (text.trim() || attachments.length === 0) return text.trim()
  return `[${attachments.length} file${attachments.length === 1 ? '' : 's'}]`
}

interface ApiThread {
  thread_id: string
  title: string
  status: string
  created_at: string
  updated_at: string
  last_message_preview?: string
  unread_count: number
  private?: boolean
}

function toThread(t: ApiThread): Thread {
  return {
    threadId: t.thread_id,
    title: t.title || 'New chat',
    status: (t.status as 'active' | 'archived') || 'active',
    createdAt: new Date(t.created_at).getTime(),
    updatedAt: new Date(t.updated_at).getTime(),
    lastMessagePreview: cleanPreview(t.last_message_preview),
    unreadCount: 0,
    private: t.private === true ? true : undefined,
  }
}

/** One page of history; a full page means older messages may exist. */
const MESSAGE_PAGE_SIZE = 50

/** A tool call as the server saved it with its reply (arguments and result are capped and redacted). */
interface ApiToolStep {
  id: string
  name: string
  args?: string
  result?: string
  duration_ms?: number
  step?: unknown
}

/** Set on replies the backend posted for a watched coding-agent session. */
interface ApiDriverMeta {
  session_id?: string
  reason?: string
  mode?: string
}

/** Set on a question an MCP client put to HQ with hq_ask. */
interface ApiSourceMeta {
  kind?: string
  caller?: string
}

interface ApiMessageMeta {
  stream?: unknown
  reasoning?: string
  tool_steps?: ApiToolStep[]
  step_credits?: unknown
  stopped?: boolean
  driver?: ApiDriverMeta | null
  source?: ApiSource | null
  offer?: ApiOffer | null
  next_steps?: unknown
  quick_kind?: unknown
  quick_replies?: unknown
  settings_cards?: unknown
  files?: unknown
  advice?: unknown
  recalled?: unknown
  work?: unknown
  notice?: unknown
  from_topics?: unknown
  changed_notes?: unknown
  turn?: unknown
  fold_offer?: unknown
  topic_cards?: unknown
  topic_rollup?: unknown
}

type ApiSource = ApiSourceMeta | string

export interface ApiMessage {
  message_id: string
  thread_id: string
  role: string
  content: string
  created_at: string
  meta?: ApiMessageMeta | null
  /** Where it was written (web, android, desktop, telegram, discord, cli); absent on older messages. */
  recorded_via?: string | null
  /** The message this one answers (swipe-to-reply). */
  reply_to?: string | null
  /** When the owner starred it; starred messages are on the Shelf. */
  starred_at?: string | null
  /** Sent off the record, or HQ's reply to such a message. */
  off_record?: boolean
}

/** The places a message can come from that are worth a label; the web app itself needs none. */
const LABELLED_VIA = ['android', 'desktop', 'telegram', 'discord', 'cli'] as const
export type RecordedVia = (typeof LABELLED_VIA)[number]

export function toRecordedVia(raw: string | null | undefined): RecordedVia | undefined {
  return LABELLED_VIA.find((v) => v === raw)
}

/** Tool arguments arrive as JSON text; anything unparsable is shown as-is. */
export function parseToolArgs(raw: string | undefined): Record<string, unknown> | undefined {
  if (!raw) return undefined
  try {
    const parsed = JSON.parse(raw) as unknown
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : { value: parsed }
  } catch {
    return { raw }
  }
}

function toToolStep(step: ApiToolStep): ToolStep {
  return {
    toolCallId: step.id,
    toolName: step.name,
    status: 'done',
    startedAt: 0,
    durationMs: step.duration_ms,
    progressMessages: [],
    inputArgs: parseToolArgs(step.args),
    words: toStepWords(step.step),
    resultOutput: step.result,
  }
}

function toSpoken(s: ApiSource | null | undefined): boolean {
  return s === 'voice'
}

function toViaMcp(s: ApiSource | null | undefined): string | undefined {
  if (typeof s === 'string') return undefined
  return s?.kind === 'mcp' ? s.caller?.trim() || 'mcp' : undefined
}

function toDriver(d: ApiDriverMeta | null | undefined): DriverMeta | undefined {
  if (!d?.session_id) return undefined
  return { sessionId: d.session_id, reason: d.reason ?? '', mode: d.mode === 'drive' ? 'drive' : 'update' }
}

/** A saved message in the store's shape: attachments split out, tool steps and reasoning from its meta. */
/** Keeps the well-formed steps of `meta.next_steps`; anything else is dropped, so a bad row shows nothing. */
export function toNextSteps(raw: unknown): NextStep[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const steps = raw.flatMap((r): NextStep[] =>
    r && typeof r.label === 'string' && typeof r.prompt === 'string' && r.label && r.prompt ? [{ label: r.label, prompt: r.prompt }] : [],
  )
  return steps.length > 0 ? steps : undefined
}

/** Keeps the short, non-empty strings of `meta.quick_replies` (at most three); anything else is dropped, so a bad row shows no buttons. */
export function toQuickReplies(raw: unknown): string[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const options = raw.filter((r): r is string => typeof r === 'string' && r.trim() !== '' && r.length <= 80).slice(0, 3)
  return options.length > 0 ? options : undefined
}

/** Keeps the whole numbers of `meta.recalled`; anything else is dropped, so a bad row shows no chip. */
export function toRecalled(raw: unknown): number[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const ids = raw.filter((n): n is number => Number.isInteger(n) && n > 0)
  return ids.length > 0 ? ids : undefined
}

/** The topics a reply drew on (`meta.from_topics`, R4); anything that is not a topic reference is dropped. */
export function toFromTopics(raw: unknown): TopicRef[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const refs = raw.flatMap((r) => parseRef(r) ?? [])
  return refs.length > 0 ? refs : undefined
}

/** HQ's offer to fold messages into a topic (`meta.fold_offer`, R6): a name and the messages. Anything else is not an offer. */
export function toFoldOffer(raw: unknown): { name: string; messageIds: string[] } | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const name = typeof r.name === 'string' ? r.name.trim() : ''
  const ids = Array.isArray(r.message_ids) ? r.message_ids.filter((x): x is string => typeof x === 'string' && x !== '') : []
  return name !== '' && name.length <= 80 && ids.length > 0 ? { name, messageIds: ids } : undefined
}

export function toThreadMessage(m: ApiMessage): ThreadMessage {
  const { text, attachments } = splitAttachments(m.content)
  const steps = m.meta?.tool_steps ?? []
  return {
    messageId: m.message_id,
    threadId: m.thread_id,
    role: m.role as 'user' | 'assistant',
    content: text,
    createdAt: new Date(m.created_at).getTime(),
    attachments: attachments.length > 0 ? attachments : undefined,
    toolSteps: steps.length > 0 ? steps.map(toToolStep) : undefined,
    stepCredits: parseStepCredits(m.meta?.step_credits),
    reasoning: m.meta?.reasoning || undefined,
    stopped: m.meta?.stopped || undefined,
    driver: toDriver(m.meta?.driver),
    viaMcp: toViaMcp(m.meta?.source),
    spoken: toSpoken(m.meta?.source) || undefined,
    offer: toOffer(m.meta?.offer),
    nextSteps: toNextSteps(m.meta?.next_steps),
    quickReplies: toQuickReplies(m.meta?.quick_replies),
    quickKind: m.meta?.quick_kind === 'steps' || m.meta?.quick_kind === 'next' ? m.meta.quick_kind : undefined,
    settingsCards: toSettingsCards(m.meta?.settings_cards),
    files: toReplyFiles(m.meta?.files),
    advice: toAdviceList(m.meta?.advice),
    recalled: toRecalled(m.meta?.recalled),
    recordedVia: toRecordedVia(m.recorded_via),
    replyTo: m.reply_to || undefined,
    starred: !!m.starred_at || undefined,
    offRecord: m.off_record === true || undefined,
    work: toWorkStamp(m.meta?.work),
    notice: toNotice(m.meta?.notice),
    fromTopics: toFromTopics(m.meta?.from_topics),
    changedNotes: toChangedNotes(m.meta?.changed_notes),
    turn: typeof m.meta?.turn === 'string' && m.meta.turn.trim() !== '' ? m.meta.turn.trim() : undefined,
    foldOffer: toFoldOffer(m.meta?.fold_offer),
    topicCards: toTopicCards(m.meta?.topic_cards),
    reportsOn: toReportsOn(m.meta?.topic_rollup),
    stream: toStreamMark(m.meta?.stream),
  }
}

export const threadApi = {
  /**
   * The main chat first, then the earlier web chats; `running` lists chats with a reply still in
   * flight. `main_thread_id` is absent from an HQ older than the one-thread change.
   */
  listThreads: (): Promise<{ threads: ApiThread[]; running?: string[]; main_thread_id?: string }> =>
    hqJson('/api/threads'),

  /** Stars or unstars a message; the server tells every tab with `message_starred`. */
  starMessage: (threadId: string, messageId: string, starred: boolean): Promise<{ message_id: string; starred_at: string | null }> =>
    hqJson(`/api/threads/${encodeURIComponent(threadId)}/messages/${encodeURIComponent(messageId)}/star`, 'POST', { starred }),

  createThread: (title: string): Promise<ApiThread> => hqJson('/api/threads', 'POST', { title }),

  /** Closes a chat off from memory (or opens it again): nothing is brought up in it or learned from it. */
  setPrivate: (threadId: string, value: boolean): Promise<{ thread_id: string; private: boolean }> =>
    hqJson(`/api/threads/${encodeURIComponent(threadId)}/private`, 'POST', { private: value }),

  /** The newest `limit` messages, or the `limit` before message `before`; oldest first either way. */
  getMessages: (threadId: string, limit = MESSAGE_PAGE_SIZE, before?: string): Promise<ApiMessage[]> => {
    const cursor = before ? `&before=${encodeURIComponent(before)}` : ''
    return hqJson(`/api/threads/${encodeURIComponent(threadId)}/messages?limit=${limit}${cursor}`)
  },

  /** The `limit` messages just newer than message `after`, oldest first. */
  getMessagesAfter: (threadId: string, limit: number, after: string): Promise<ApiMessage[]> =>
    hqJson(`/api/threads/${encodeURIComponent(threadId)}/messages?limit=${limit}&after=${encodeURIComponent(after)}`),

  /** Send now over HTTP, for a page whose socket dropped: ends the reply and answers the waiting message. */
  sendNowThread: (threadId: string): Promise<void> =>
    hqJson(`/api/threads/${encodeURIComponent(threadId)}/send-now`, 'POST'),

  /** Stop over HTTP, for a page whose socket dropped. Ends the reply for every tab. */
  stopThread: (threadId: string): Promise<void> =>
    hqJson(`/api/threads/${encodeURIComponent(threadId)}/stop`, 'POST'),
}

/** Reload the chat list, and mark chats whose reply is still running on the server. */
export async function refreshThreads(): Promise<Thread[]> {
  const res = await threadApi.listThreads()
  const threads = (res.threads ?? []).map((t) => ({ ...toThread(t), main: t.thread_id === res.main_thread_id || undefined }))
  const store = useThreadStore.getState()
  store.setThreads(threads)
  const finished = store.syncRunning(res.running ?? [])
  await Promise.all(finished.map((id) => loadMessages(id).catch(() => {})))
  return threads
}

/**
 * Load a chat's newest saved messages. Older pages already loaded are kept.
 * A running reply is not saved yet, so it does not stop this: opening a busy chat shows what was said before.
 * It waits only while a message sent from here is unconfirmed, which the saved page would show twice.
 */
export async function loadMessages(threadId: string): Promise<void> {
  const remote = await threadApi.getMessages(threadId, MESSAGE_PAGE_SIZE)
  const store = useThreadStore.getState()
  if (store.live[threadId] && store.threadMessages[threadId]?.some((m) => m.messageId.startsWith('local-'))) return
  store.mergeLatest(threadId, remote.map(toThreadMessage), remote.length === MESSAGE_PAGE_SIZE)
}

/** Fetch the page before the oldest loaded message. Resolves to whether more are left. */
export async function loadOlderMessages(threadId: string): Promise<boolean> {
  const oldest = useThreadStore.getState().threadMessages[threadId]?.find((m) => !m.messageId.startsWith('local-'))
  if (!oldest) return false
  const older = await threadApi.getMessages(threadId, MESSAGE_PAGE_SIZE, oldest.messageId)
  const more = older.length === MESSAGE_PAGE_SIZE
  useThreadStore.getState().prependMessages(threadId, older.map(toThreadMessage), more)
  return more
}

/** Create an empty chat and put it at the top of the list. */
export async function newThread(title = 'New chat'): Promise<string> {
  const t = await threadApi.createThread(title)
  const store = useThreadStore.getState()
  store.addThread(toThread(t))
  store.setThreadMessages(t.thread_id, [])
  return t.thread_id
}
