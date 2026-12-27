import { HqHttpError, hqJson } from './hqAuth'
import { t } from '~/strings'
import type { AskMeta } from './askApi'
import type { TopicRef } from './topicRef'
import type { Waiting } from './waiting'

export type NotificationKind = 'action_needed' | 'value_item'
export type NotificationState = 'pending' | 'approved' | 'dismissed' | 'expired'

interface NotificationMetadata {
  artifact_path?: string
  score?: number
  extra?: Record<string, string>
  /** A page of the web app the item opens, such as /tasks. */
  link?: string
  /** The dialog an agent waits at, when the item is about one. */
  dialog?: NotificationDialog
  /** The tool call the request would run, as the server recorded it. */
  approval?: ApprovalQuote
  /** The same request laid out to be read, when HQ kept the call behind the card. */
  request?: RequestView
  /** What became of a connection's request once answered, in a sentence. */
  outcome?: string
  /** Set on the item a new sign-in leaves: the device that signed in. */
  sign_in?: { device_id: string }
  /** A structured question HQ asks (`ask_owner`); such an item never carries `approval`. */
  ask?: AskMeta
}

export interface RequestMail {
  kind: 'send' | 'reply' | 'forward' | 'draft'
  from?: string
  to: string[]
  cc: string[]
  bcc: string[]
  subject?: string
  /** The whole message as text. */
  body: string
  /** It was formatted (HTML) and `body` is its words. */
  formatted: boolean
  /** Files the call names that the mail service holds. */
  attachments: string[]
  original?: { id: string; from?: string; subject?: string }
  quotes_original: boolean
  adds_signature: boolean
  send_at?: string
  also: { label: string; value: string }[]
}

/** A request laid out to be read (`hq_tools::request_view`). */
export interface RequestView {
  does: string
  /** The connection asking; absent for HQ itself. */
  who?: string
  mail?: RequestMail
  rows?: { label: string; value: string }[]
  /** Files HQ itself says go with it; one with a path can be opened. */
  files?: { name: string; path?: string; bytes?: number }[]
  notes?: string[]
  /** The asking agent's own reason. */
  why?: string
}

/** What a request would run, and whether allowing it loses something (a delete, an overwrite). */
export interface ApprovalQuote {
  tool: string
  args: Record<string, unknown> | null
  loses: boolean
  /** The word for the Allow button when it loses something ("delete"); null for a plain request. */
  verb: string | null
  /** The web chat that asked; null for another chat app or a chat not saved yet. */
  thread_id?: string | null
  /** The whole site a fetch request can be allowed for. */
  site?: string | null
  /** The folder this call works in, which the chat can be allowed to work in without asking. */
  folder?: string | null
  /** The kind of command on a computer this chat can be allowed to run there without asking. */
  pattern?: { label: string; runs_code: boolean } | null
  /** Set when the card offers "always allow this here": the project and the one destination HQ read from the computer. */
  rule?: { project: string; destination: string; shape: string; /** What it lets run, in words: `pushing acme/widgets:feat-a`, `git commit in /work/app on laptop`. Absent from an older HQ, which only offered pushes. */ what?: string } | null
  /** Approvals for commands and edits this chat raised lately, and when the card starts offering a way out. */
  recent_requests?: number
  nudge_at?: number
  /** What the card shows in full in place of the raw arguments, read from the bound call: absent for most tools and from an older HQ. */
  summary?: ApprovalSummaryRow[] | null
  /** True when the chat had read outside text before asking; absent on older HQ or non-owner-approval cards. */
  tainted?: boolean
  /** False when the facts above were cut or do not fit a card. Absent from an older HQ. */
  summary_complete?: boolean
  /** Why the card must be opened before Allow (`long_request`, `outside_text`); null when Allow may sit on the closed card; absent from an older HQ. */
  read_first?: 'long_request' | 'outside_text' | null
  /** HQ's own explanation, without the arguments and the fixed lines around them. Absent from an older HQ. */
  words?: string | null
}

export interface ApprovalSummaryRow {
  label: string
  value: string
}

/** A blocked agent's dialog as the server read it (`metadata.dialog`). */
export interface NotificationDialog {
  session_id: string
  seq: number
  kind: string
  question: string | null
  command: string | null
  options: { id: number; label: string; remember?: boolean; typed?: boolean }[]
  /** The one-time yes a button may pick; null when only the agent's own page can answer. */
  approve: { id: number; label: string | null } | null
  answered: boolean
  /** Allowing this loses something, so the button is red and names it. */
  loses?: boolean
  verb?: string | null
}

export interface NotificationItem {
  id: string
  kind: NotificationKind
  category: string
  title: string
  description: string
  state: NotificationState
  created_at: string
  metadata: NotificationMetadata
  actions: string[]
  /** The owner opened it, or marked everything read since it arrived. Absent from an older HQ. */
  read?: boolean
  /** What it is about; the owner silences a topic, never one item. */
  topic?: string
  /** Its topic is silenced: listed, but no notification and no count on the badge. */
  silenced?: boolean
  /** Where the Inbox draws it, decided by HQ: stopped on the owner, a result to glance at, or open but silent. */
  section?: 'needs' | 'away' | 'quiet'
  /** Only the owner can decide it (a sign-in, a connector, a block that would lose work). Absent from an older HQ. */
  owner_only?: boolean
  /** Who it is from: `you`, `helpers` or `system`. Absent from an older HQ. */
  source_group?: string
  /** The web chat this item belongs to, or null when it does not belong to one chat. Absent from an older HQ. */
  chat?: string | null
  /** The topic whose own chat that is; absent for the main chat and from an older HQ. */
  chat_topic?: TopicRef
  /** Why it left Needs you by itself: `auto_tidy:<rule>`, or `hq_cleared:<rule>: <HQ's note>` when HQ cleared it. */
  expired_reason?: string
  /** The kind of ask in plain words, its risk tier and whether it may sit in "Approve all". Absent from an older HQ. */
  notice_words?: { label?: string; tier?: string; batch?: boolean }
  /** What each place may offer for this approval, decided once by HQ, and the one plain line of the whole request. Absent for anything that is not a plain approval and from an older HQ. */
  reach?: ApprovalReach
  /** For anything that waits on the owner: its kind, buttons and quote. Absent for every other item. */
  waiting?: Waiting
}

/** A place an approval can be answered from. `app` is HQ's own card and banner; the rest name where an answer came from. */
export type ReachPlace = 'app' | 'home' | 'shade' | 'bar' | 'desktop' | 'lock' | 'wrist'
/** `allow`: Decline and Allow once. `decline`: Decline, and Open for the rest. `open`: Open only. */
export type ReachWord = 'allow' | 'decline' | 'open'
export interface ApprovalReach {
  places: Partial<Record<ReachPlace, ReachWord>>
  /** The whole request in one plain line; absent when it does not fit one. */
  line?: string
}

/** A waiting approval the server marks as low risk with nothing to read first: R0 or R1, and nothing else. */
export function isBatchable(n: NotificationItem): boolean {
  return n.state === 'pending' && !!n.metadata.approval && !n.metadata.dialog && n.actions.includes('approve') && n.notice_words?.batch === true
}

/** Approves these low-risk cards in one tap. The server checks each one again and leaves any that need their own look. */
export function approveLowRisk(ids: string[]): Promise<{ approved: string[]; skipped: { id: string; reason: string }[] }> {
  return hqJson('/api/notifications/approve-low-risk', 'POST', { ids })
}

/** HQ's own words for why it cleared an item, or null for an item the tidy or the owner moved. */
export function clearedNote(reason: string | undefined): string | null {
  const m = /^hq_cleared:[a-z_]+: (.+)$/s.exec(reason ?? '')
  return m ? m[1].trim() : null
}

/**
 * A request from a helper session that its own parent, chat or policy answers. It is listed under helpers and never
 * counted as Needs you. An older HQ sends neither field, so nothing is treated as handled there.
 */
export function isFleetHandled(item: Pick<NotificationItem, 'owner_only' | 'source_group'>): boolean {
  return item.source_group === 'helpers' && item.owner_only === false
}

export const SILENCE_TOPICS = ['helpers', 'tasks', 'tips', 'upkeep', 'email'] as const
export type SilenceTopic = (typeof SILENCE_TOPICS)[number]

/** The topic an item can be silenced by; null for what HQ asks itself, which always gets through. */
export function silenceTopicOf(item: Pick<NotificationItem, 'topic'>): SilenceTopic | null {
  return (SILENCE_TOPICS as readonly string[]).includes(item.topic ?? '') ? (item.topic as SilenceTopic) : null
}

export interface SilenceRow {
  topic: string
  silenced: boolean
  /** When it ends by itself; null until it is turned back on. */
  until: string | null
}

export interface Silences {
  pause: SilenceRow
  topics: SilenceRow[]
}

export function fetchSilences(): Promise<Silences> {
  return hqJson('/api/notifications/silences')
}

/** Silences a topic, or everything with `all`; without minutes it lasts until turned back on. */
export function silenceTopic(topic: SilenceTopic | 'all', minutes?: number): Promise<Silences> {
  return hqJson('/api/notifications/silences', 'POST', minutes ? { topic, minutes } : { topic })
}

export function unsilenceTopic(topic: SilenceTopic | 'all'): Promise<Silences> {
  return hqJson(`/api/notifications/silences/${encodeURIComponent(topic)}`, 'DELETE')
}

interface NotificationsResponse {
  /** How many results wait under While you were away. */
  away_count?: number
  notifications: NotificationItem[]
  unread_count: number
  pending_approvals_count: number
  /** Updates that arrived since the owner last read them. Absent from an older HQ. */
  unread_updates_count?: number
}

interface ListNotificationsFilter {
  state?: 'pending' | 'all' | 'resolved' | 'history'
  category?: 'all' | 'value' | 'system'
  limit?: number
}

export async function fetchNotificationsClient(filter?: ListNotificationsFilter): Promise<NotificationsResponse> {
  const qs = new URLSearchParams()
  if (filter?.state) qs.set('state', filter.state)
  if (filter?.category) qs.set('category', filter.category)
  if (filter?.limit) qs.set('limit', String(filter.limit))

  return hqJson(`/api/notifications?${qs.toString()}`)
}

/** What an answer may carry beyond its name: a starter for a sandbox grant, or when a reminder rings again. */
export interface NotificationActionOpts {
  starter?: string
  /** Snooze for this many minutes. */
  minutes?: number
  /** Snooze until this time, in epoch seconds. Wins over `minutes`. */
  until?: number
  /** With a no to a connection's request: why, for it to read. */
  note?: string
  /** Where the answer came from, when it is not HQ's own card: HQ checks the answer against what that place was offered. */
  from?: Exclude<ReachPlace, 'app'>
}

export function executeNotificationAction(
  id: string,
  action: 'approve' | 'allow_task' | 'allow_repo' | 'allow_login_repo' | 'allow_starter' | 'reject' | 'dismiss' | 'done' | 'snooze' | string,
  opts?: NotificationActionOpts
): Promise<{ success: boolean; new_state: string; message: string }> {
  const body = { action, ...(opts?.starter ? { starter: opts.starter } : {}), ...(opts?.minutes ? { minutes: opts.minutes } : {}), ...(opts?.until ? { until: opts.until } : {}), ...(opts?.from ? { from: opts.from } : {}), ...(opts?.note ? { note: opts.note } : {}) }
  return hqJson(`/api/notifications/${encodeURIComponent(id)}/action`, 'POST', body)
}

/** Sites that stopped asking because the owner allowed them in several chats. */
export async function fetchTrustedSites(): Promise<{ sites: string[]; domains: string[] }> {
  return hqJson<{ sites: string[]; domains: string[] }>('/api/fetch-sites')
}

export function addTrustedDomain(domain: string): Promise<unknown> {
  return hqJson('/api/fetch-sites', 'POST', { domain })
}

export function forgetTrustedSite(site: string): Promise<unknown> {
  return hqJson(`/api/fetch-sites/${encodeURIComponent(site)}`, 'DELETE')
}

/** Marks everything waiting as read. Nothing is answered and nothing leaves its list. */
export function markAllNotificationsRead(): Promise<{ ok: boolean }> {
  return hqJson('/api/notifications/read-all', 'POST')
}

/** The owner opened one item. */
export function markNotificationRead(id: string): Promise<{ ok: boolean }> {
  return hqJson(`/api/notifications/${encodeURIComponent(id)}/read`, 'POST')
}

/** Puts every update away, into Done, and names them for Undo. A request is never touched. */
export function clearAllUpdates(): Promise<{ ok: boolean; ids?: string[] }> {
  return hqJson('/api/notifications/archive-all', 'POST')
}

/** Empties the Done list. */
export function clearDoneList(): Promise<{ ok: boolean }> {
  return hqJson('/api/notifications/clear-done', 'POST')
}

/** Puts one cleared update back (Undo of a single dismiss). HQ answers 409 when it changed since. */
export function restoreNotification(id: string): Promise<{ ok: boolean }> {
  return hqJson(`/api/notifications/${encodeURIComponent(id)}/restore`, 'POST')
}

/** Puts a set of cleared updates back (Undo of "Clear all updates"). */
/** Puts back agent-dialog notices cleared from the Inbox: the catch-up card's Undo and Restore in Done. */
export function restoreClearedDialogs(ids: string[]): Promise<{ ok: boolean; restored: number }> {
  return hqJson('/api/notifications/restore-cleared', 'POST', { ids })
}

export function restoreNotifications(ids: string[]): Promise<{ ok: boolean }> {
  return hqJson('/api/notifications/restore', 'POST', { ids })
}

/** The ids "Clear all updates" would clear: pending updates only, never a Needs-you request. */
/** Which Inbox tab an item belongs to: Needs you waits for an answer, Updates only tell, Done is answered or cleared. */
export type InboxTab = 'pending' | 'all' | 'resolved'

export function inInboxTab(item: Pick<NotificationItem, 'state' | 'kind'>, tab: InboxTab): boolean {
  if (tab === 'resolved') return item.state !== 'pending'
  if (item.state !== 'pending') return false
  return tab === 'pending' ? item.kind === 'action_needed' : item.kind !== 'action_needed'
}

const HTTP_CONFLICT = 409

export type ThreadRefresh = () => Promise<void> | void

export type ReviewedSafeOutcome =
  | { kind: 'ok' }
  | { kind: 'changed'; message: string }
  | { kind: 'error'; message: string }

/** Marks outside-text replies in this chat up to `through` (the newest rendered message id) as reviewed by the owner. */
export function markThreadReviewed(threadId: string, through: string): Promise<{ reviewed: number }> {
  return hqJson(`/api/chat/threads/${encodeURIComponent(threadId)}/reviewed`, 'POST', { through })
}

/** Runs one reviewed-safe submission: on 409 refreshes the thread and tells the owner the chat changed. */
export async function submitReviewedSafe(
  threadId: string,
  through: string,
  deps: {
    mark?: (threadId: string, through: string) => Promise<{ reviewed: number }>
    refresh?: (threadId: string) => Promise<void> | void
  } = {},
): Promise<ReviewedSafeOutcome> {
  const mark = deps.mark ?? markThreadReviewed
  const refresh = deps.refresh
  try {
    await mark(threadId, through)
    return { kind: 'ok' }
  } catch (e) {
    if (e instanceof HqHttpError && e.status === HTTP_CONFLICT) {
      try {
        await refresh?.(threadId)
      } catch {
        // Still tell the owner the chat changed even if the refresh fails.
      }
      return { kind: 'changed', message: t('chat_reviewed_changed') }
    }
    return { kind: 'error', message: e instanceof Error ? e.message : t('notice_action_try_again') }
  }
}

export function clearableUpdateIds(items: NotificationItem[]): string[] {
  return items.filter((i) => i.state === 'pending' && i.kind === 'value_item').map((i) => i.id)
}

/** A finished piece of work waiting for the owner's tap (`docs/HANDOFFS.md`). */
export interface StagedHandoff {
  id: string
  kind: string
  title: string
  /** The inbox item that carries its Approve and Reject, as `val_<id>`. */
  item_id: string | null
  tainted: boolean
  /** It replaces a note, so it always gets its own look. */
  replace: boolean
}

export async function fetchHandoffs(): Promise<StagedHandoff[]> {
  return (await hqJson<{ handoffs: StagedHandoff[] }>('/api/handoffs')).handoffs
}

/** One tap for everything that waits and is safe to file together; the rest stays for a look. */
export function fileSafeHandoffs(): Promise<{ filed: number; failed: number; left_for_you: number }> {
  return hqJson('/api/handoffs/file-safe', 'POST')
}
