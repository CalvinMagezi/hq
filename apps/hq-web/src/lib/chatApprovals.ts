import { isFleetHandled, type NotificationItem } from './notificationsApi'
import { isSandboxGrantNotification, parseSandboxGrantNotification } from './sandboxGrantsApi'
import { SECRET_REQUEST_SOURCE } from './secretsApi'

const SAID = 'You said:'
const OWNER_APPROVAL_SOURCE = 'owner-approval'


/** Whether a notification waits for an owner decision (as opposed to a dismiss-only update or fleet-handled helper item). */
export function needsOwnerAnswer(item: NotificationItem): boolean {
  if (item.category === SECRET_REQUEST_SOURCE) return false
  if (item.kind !== 'action_needed' || item.silenced || isFleetHandled(item)) return false
  if (item.metadata.dialog && !item.metadata.dialog.answered) return true
  return item.actions.some((a) => a !== 'dismiss' && a !== 'acknowledge')
}

/**
 * Whether an approval card may show an inline Allow button without opening Details first.
 * A card with neither a structured summary nor taint information must open Details first.
 */
export function canAllowInline(item: NotificationItem): boolean {
  const approval = item.metadata.approval
  if (!approval) return false
  const hasSummary = Boolean(approval.summary?.length)
  const hasTaintInfo = typeof approval.tainted === 'boolean'
  if (!hasSummary && !hasTaintInfo) return false
  // After outside text, only a card whose summary says what it does may answer inline, and not one that loses something.
  if (approval.tainted === true && (!hasSummary || approval.loses)) return false
  return true
}

/** Whether the card must be opened before Allow: HQ's one rule when it sends it, the older local rule otherwise. */
export function mustReadFirst(item: NotificationItem): boolean {
  const first = item.metadata.approval?.read_first
  return first === undefined ? !canAllowInline(item) : first !== null
}

/**
 * Whether the yes runs a tool HQ can quote. An offer or a reminder has only its words, so its card shows
 * those and never "could not read what this will run". A tool request whose record is gone still says it.
 */
export function runsSomething(item: NotificationItem): boolean {
  return Boolean(item.metadata.approval) || item.category === OWNER_APPROVAL_SOURCE
}

function belongsToThread(item: NotificationItem, threadId: string, watched: Set<string>): boolean {
  if (item.chat !== undefined) return item.chat === threadId
  if (item.metadata.approval?.thread_id === threadId) return true
  if (watched.size > 0 && isSandboxGrantNotification(item)) {
    const sid = parseSandboxGrantNotification(item).sessionId
    return sid !== null && watched.has(sid)
  }
  return false
}

/** The items needing an owner answer (and recently resolved ones) that belong to one web chat, oldest first. */
export function approvalsForThread(
  items: NotificationItem[],
  threadId: string | null,
  sessionIds: readonly string[] = [],
): NotificationItem[] {
  if (!threadId) return []
  const watched = new Set(sessionIds)
  return items
    .filter((i) => belongsToThread(i, threadId, watched) && (i.state !== 'pending' || needsOwnerAnswer(i)))
    .sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** Pending owner-answer items with `chat === null` ("Not from this chat"), oldest first. */
export function otherChatApprovals(items: NotificationItem[]): NotificationItem[] {
  return items
    .filter((i) => i.state === 'pending' && i.chat === null && needsOwnerAnswer(i))
    .sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** A voice turn's request starts "You said: “…”"; the words heard and the rest of HQ's description, apart. */
export function splitSaid(description: string): { said: string | null; rest: string } {
  const text = description.trim()
  if (!text.startsWith(SAID)) return { said: null, rest: text }
  const [first, ...more] = text.split('\n')
  return { said: first.trim(), rest: more.join('\n').trim() }
}

/**
 * One live Allow once per screen. While the pane shows Needs you the thread keeps only a stub for each request; otherwise
 * the oldest request is live in the thread and the rest wait behind it as stubs.
 */
export function liveAndStubs<T>(pending: T[], paneShowsNeeds: boolean): { live: T[]; stubs: T[] } {
  const live = paneShowsNeeds ? [] : pending.slice(0, 1)
  return { live, stubs: pending.filter((i) => !live.includes(i)) }
}

/**
 * Requests that belong to no chat keep to the same rule: one is live, and only when this chat has none of its own to
 * answer. The rest are one line, so the conversation keeps the screen however many are waiting.
 */
export function foldOthers<T>(others: T[], paneShowsNeeds: boolean, ownLive: boolean): { live: T | null; behind: T[] } {
  if (paneShowsNeeds || ownLive || others.length === 0) return { live: null, behind: others }
  return { live: others[0], behind: others.slice(1) }
}
