const BADGE_CAP = 99

export interface InboxBadge {
  label: string
  aria: string
}

/** Null when there is nothing to show, so callers render no badge at all. */
export function inboxBadge(count: number): InboxBadge | null {
  const n = Math.floor(count)
  if (!Number.isFinite(n) || n < 1) return null
  return {
    label: n > BADGE_CAP ? `${BADGE_CAP}+` : String(n),
    aria: `${n} unread ${n === 1 ? 'notification' : 'notifications'}`,
  }
}

/**
 * The page title with the count of things that wait for the person in front, "(3) Chat · HQ". A
 * browser tab shows it, and the desktop app reads it for its Dock icon. Nothing waits: the plain title.
 */
export function titleWithWaiting(title: string, waiting: number): string {
  const n = Math.floor(waiting)
  if (!Number.isFinite(n) || n < 1) return title
  return `(${n > BADGE_CAP ? `${BADGE_CAP}+` : n}) ${title}`
}
