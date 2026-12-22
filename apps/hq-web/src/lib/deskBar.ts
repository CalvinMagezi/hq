// The desk bar's own rules (the /bar page of the desktop app): which waiting request it leads with and
// what a key does there. Kept apart from the page so both are tested without a browser.
import { approvalKeyAction } from '~/components/ui/ApprovalCard'
import type { NotificationItem } from '~/lib/notificationsApi'
import { trayItems } from '~/lib/needsTray'
import { isSandboxGrantNotification } from '~/lib/sandboxGrantsApi'

/** The words of an answer the bar can give: the safe one declines, the other allows once. */
export const SAFE_ACTION = 'reject'
export const OTHER_ACTION = 'approve'

/** How often the bar looks for a new request while it is showing. */
export const BAR_POLL_MS = 3000
const BAR_LIST_LIMIT = 50

export { BAR_LIST_LIMIT }

/**
 * Whether the bar may answer this item. Only a plain approval of a tool call: a sign-in, a pairing, a
 * connector or a block that would lose work is the owner's to decide in the app (`owner_only`), and a
 * sandbox grant or an agent's dialog needs more than a yes or no.
 */
export function barCanAnswer(item: NotificationItem): boolean {
  if (item.state !== 'pending' || item.kind !== 'action_needed') return false
  // HQ decided once what the bar may offer for this one; an older HQ sends nothing, and the rule below stands.
  if (item.reach) return item.reach.places.bar === 'allow' && item.actions.includes(SAFE_ACTION) && item.actions.includes(OTHER_ACTION)
  if (item.owner_only || isSandboxGrantNotification(item) || item.metadata.dialog) return false
  if (!item.metadata.approval?.tool) return false
  return item.actions.includes(SAFE_ACTION) && item.actions.includes(OTHER_ACTION)
}

/** The requests the bar can answer, oldest first: the one that has waited longest leads. */
export function barRequests(items: NotificationItem[]): NotificationItem[] {
  return items.filter(barCanAnswer).sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** The kinds whose own buttons HQ names are enough to answer from the bar, without a key. */
const BAR_BUTTON_KINDS = ['ask', 'desk_cap', 'paused_helper']

/** Whether the bar draws this item's buttons: a question with one-tap answers, a capped desk, a paused helper. */
export function barCanTap(item: NotificationItem): boolean {
  const w = item.waiting
  return Boolean(w && w.quick && BAR_BUTTON_KINDS.includes(w.kind))
}

/**
 * What the bar steps through: the same items as the tray that hold work up. The ones it can answer come
 * first; the others are named, so the owner knows to open HQ.
 */
export function barStack(items: NotificationItem[]): NotificationItem[] {
  const answerable = barRequests(items)
  const rest = trayItems(items).filter((i) => i.waiting.blocks && !answerable.some((a) => a.id === i.id))
  return [...answerable, ...rest.filter(barCanTap), ...rest.filter((i) => !barCanTap(i))]
}

export type BarKeyAction = 'safe' | 'allow' | 'hide' | 'to-message' | 'ignore'

export interface BarKeyInput {
  key: string
  altKey?: boolean
  metaKey?: boolean
  ctrlKey?: boolean
  shiftKey?: boolean
  isComposing?: boolean
  /** The key was pressed with the message box focused. */
  inMessageBox: boolean
  /** A request is shown and no answer is on its way. */
  hasRequest: boolean
  busy?: boolean
  targetHandlesOwnEnter?: boolean
}

/**
 * What a key does in the bar. Esc hides. Enter on the request takes the safe answer and nothing else
 * (Cmd or Ctrl Enter allows, as in the chat's card). Tab from the request moves to the message box. In the
 * message box Enter is the box's own (it sends), so it never answers a request.
 */
export function barKeyAction(e: BarKeyInput): BarKeyAction {
  if (e.isComposing) return 'ignore'
  if (e.key === 'Escape') return 'hide'
  if (e.key === 'Tab' && !e.shiftKey && !e.inMessageBox && e.hasRequest) return 'to-message'
  if (e.key !== 'Enter' || e.inMessageBox || !e.hasRequest) return 'ignore'
  const outcome = approvalKeyAction(
    {
      key: e.key,
      metaKey: e.metaKey,
      ctrlKey: e.ctrlKey,
      altKey: e.altKey,
      shiftKey: e.shiftKey,
      targetHandlesOwnEnter: e.targetHandlesOwnEnter,
    },
    { busy: e.busy },
  )
  if (outcome === 'decline') return 'safe'
  return outcome === 'allow' ? 'allow' : 'ignore'
}

/** The address the page asks the app to hide the bar with: the shell refuses the move and hides. */
export const HIDE_ADDRESS = 'hq-desktop://deskbar-hide'
