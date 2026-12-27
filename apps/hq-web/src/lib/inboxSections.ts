// What the Inbox's first screen holds. HQ decides where each item goes (`section`); this only orders
// what it was given and picks out what the history keeps under Also waiting.
import { cardKind, type CardKind } from './inboxCard'
import type { NotificationItem } from './notificationsApi'

/** This many cards of what needs the owner show whole; the rest fold into one line. */
export const INBOX_CARDS = 2
/** While you were away never holds more lines than this; the rest are in the history. */
export const AWAY_LINES = 5

/** A result HQ filed under While you were away that the owner has not seen. */
export const isUnseenResult = (n: NotificationItem): boolean => n.state === 'pending' && n.section === 'away' && n.read !== true

const KIND_ORDER: CardKind[] = ['sign_in', 'ask', 'question', 'approval', 'task_check', 'stuck', 'update']
/** A sign-in first, then a reminder that rang, then questions before approvals. */
const rank = (n: NotificationItem): number => (n.kind === 'value_item' ? 0.5 : KIND_ORDER.indexOf(cardKind(n)))

/** What is stopped until the owner acts: urgent first, then the one that has waited longest. */
export function needsOf(items: NotificationItem[]): NotificationItem[] {
  return items
    .filter((n) => n.state === 'pending' && n.section === 'needs')
    .sort((a, b) => rank(a) - rank(b) || Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** The results not seen yet, newest first. */
export function awayOf(items: NotificationItem[]): NotificationItem[] {
  return items.filter(isUnseenResult).sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))
}

/** Requests still open that never ask for attention: a silenced topic, a helper's own, a held change. */
export function alsoWaitingOf(items: NotificationItem[]): NotificationItem[] {
  return items.filter((n) => n.state === 'pending' && n.kind === 'action_needed' && n.section === 'quiet')
}

/** A result that reports trouble, so it is not drawn with the green tick of a good one. */
export const isTrouble = (title: string): boolean => ['low', 'failed', 'error', 'stuck', 'offline', 'full'].some((w) => new RegExp(`\\b${w}\\b`, 'i').test(title))
