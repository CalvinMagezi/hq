import { t } from '~/strings'
import type { NotificationItem } from '~/lib/notificationsApi'

/** Sources of the two Sign-off items that are not approvals (crates/hq-tools/src/desk_cap.rs, crates/hq-web/src/pairing_pending.rs). */
const DESK_CAP_SOURCE = 'desk-cap'
const PAIRING_SOURCE = 'desktop-pairing'
const RAISE = 'raise_cap'
const STOP = 'stop_desk'

export type SignOffKind = 'desk_cap' | 'pairing'

export function signOffKind(n: NotificationItem): SignOffKind | null {
  const source = n.metadata.extra?.source_task
  if (source === DESK_CAP_SOURCE) return 'desk_cap'
  if (source === PAIRING_SOURCE) return 'pairing'
  return null
}

interface Props {
  notification: NotificationItem
  kind: SignOffKind
  busy: boolean
  onAction(action: string): void
}

/**
 * A desk at its cap is raised or stopped here. A pairing request is never answered here: its one
 * button opens the desktop app, where the six digits are typed.
 */
export function SignOffActions({ notification, kind, busy, onAction }: Props) {
  if (kind === 'desk_cap') {
    return (
      <div className="a-card-actions">
        <button type="button" className="a-btn danger" disabled={busy} onClick={() => onAction(STOP)}>
          {t('desk_cap_stop')}
        </button>
        <button type="button" className="a-btn" disabled={busy} onClick={() => onAction(RAISE)}>
          {t('desk_cap_raise')}
        </button>
      </div>
    )
  }
  const link = notification.metadata.extra?.desktop_link
  return (
    <div className="a-card-actions">
      <button type="button" className="a-btn secondary" disabled={busy} onClick={() => onAction('dismiss')}>
        {t('inbox_clear')}
      </button>
      {link && (
        <a className="a-btn" href={link}>
          {t('pairing_open_desktop')}
        </a>
      )}
    </div>
  )
}
