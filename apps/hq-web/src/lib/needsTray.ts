// The Needs you tray: what waits for the owner, on every page that does not already show it. HQ says
// which items wait, which of them hold work up, and what each button does (`waiting`).
import type { NotificationItem } from '~/lib/notificationsApi'
import type { Waiting } from '~/lib/waiting'
import { t } from '~/strings'

export type TrayItem = NotificationItem & { waiting: Waiting }

/** Pages where the same cards are already in front of the owner: the chat, Needs you and the desk bar. */
const COVERED = [/^\/chat(\/|$)/, /^\/inbox(\/|$)/, /^\/notifications(\/|$)/, /^\/bar(\/|$)/, /^\/signin/, /^\/setup/, /^\/connect/]

export function trayHiddenOn(pathname: string): boolean {
  return COVERED.some((re) => re.test(pathname))
}

/** The topic whose chat is on screen, which shows its own requests above its message box. */
const openTopic = (pathname: string): string | undefined => /^\/topics\/([^/]+)/.exec(pathname)?.[1]

/**
 * Everything that waits, what holds work up first, each group oldest first. What the Inbox keeps quiet stays quiet, and so does the
 * topic open at [pathname]: one request is never answered in two places on one screen.
 */
export function trayItems(items: NotificationItem[], pathname = ''): TrayItem[] {
  const open = openTopic(pathname)
  return items
    .filter((i): i is TrayItem => i.state === 'pending' && !i.silenced && i.section !== 'quiet' && Boolean(i.waiting) && !(open && i.chat_topic?.id === open))
    .sort((a, b) => Number(b.waiting.blocks) - Number(a.waiting.blocks) || Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** The strip can draw these buttons itself; a question, a helper's prompt or a sign-out is answered on its card. */
export function stripCanDraw(waiting: Waiting): boolean {
  return waiting.buttons.every((b) => b.call.type === 'action' || b.call.type === 'open')
}

/** How HQ opens the notice of a helper at a prompt. It names a session id, which nobody can use. */
const HELPER_AT_PROMPT = /^Session \S+ on \S+ is (blocked on a prompt or approval|waiting at a prompt)/

/**
 * The one line under the title: what would be sent, else what a helper asks to do, else HQ's line of
 * the request, else the first line of it.
 */
export function trayLine(item: NotificationItem): string {
  const line = askLine(item)
  // Raised in a topic's own chat: the tag says which, since the owner may be reading something else.
  return item.chat_topic ? [`#${item.chat_topic.tag}`, line].filter(Boolean).join(' · ') : line
}

function askLine(item: NotificationItem): string {
  const quote = item.waiting?.quote
  if (quote) return [quote.to, quote.lines.join(' ')].filter(Boolean).join(': ')
  const dialog = item.metadata.dialog
  if (dialog?.command || dialog?.question) return (dialog.command ?? dialog.question)!.replace(/\s+/g, ' ').trim()
  if (HELPER_AT_PROMPT.test(item.description)) return t('tray_helper_asks')
  return item.reach?.line ?? item.description.split('\n').map((l) => l.trim()).find(Boolean) ?? ''
}
