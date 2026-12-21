// The banner that shows a waiting approval on every page of the app but the ones that already show it.
// Which buttons it draws comes from `reach.places.app` (HQ decides once); an older HQ sends none, and
// then the banner only points to Needs you.
import type { NotificationItem } from '~/lib/notificationsApi'

/** Where an approval is already in front of the owner: the chat's own cards, the Needs you list and the desk bar. */
const COVERED = [/^\/chat(\/|$)/, /^\/inbox(\/|$)/, /^\/notifications(\/|$)/, /^\/bar(\/|$)/, /^\/signin/, /^\/setup/, /^\/connect/]

export function bannerHiddenOn(pathname: string): boolean {
  return COVERED.some((re) => re.test(pathname))
}

/** The plain approvals that wait for the owner, oldest first: what HQ said the app may offer something for. */
export function bannerRequests(items: NotificationItem[]): NotificationItem[] {
  return items
    .filter((i) => i.state === 'pending' && i.kind === 'action_needed' && i.reach && i.actions.includes('approve') && i.actions.includes('reject'))
    .sort((a, b) => Date.parse(a.created_at) - Date.parse(b.created_at))
}

/** Allow sits on the banner only when HQ said the app may offer it for a closed card; otherwise the banner says Review. */
export function bannerCanAllow(item: NotificationItem): boolean {
  return item.reach?.places.app === 'allow'
}

/** The line the banner shows: HQ's plain line of the whole request, else the title. */
export function bannerLine(item: NotificationItem): string {
  return item.reach?.line ?? item.title
}
