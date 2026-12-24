import { Link } from '@tanstack/react-router'
import { t } from '~/strings'
import { cardKind, helperIdOf, taskCheckId } from '~/lib/inboxCard'
import type { NotificationItem } from '~/lib/notificationsApi'
import { peekOnClick } from '~/lib/peek'
import { SignOffActions, signOffKind } from './SignOffItem'
import { WaitingButtons } from './WaitingButtons'

/**
 * Items HQ lists with "approve" that are never answered with Allow: approving one would only clear the notice, or
 * say yes to something its words do not ask. Each has its own buttons, the same on the card and on the details page.
 */
export function hasOwnAnswer(n: NotificationItem): boolean {
  const kind = cardKind(n)
  const waits = n.waiting?.kind
  return kind === 'task_check' || kind === 'stuck' || waits === 'paused_helper' || waits === 'secret' || signOffKind(n) !== null
}

interface Props {
  notification: NotificationItem
  busy: boolean
  onAction(action: string): void
}

export function OwnAnswer({ notification: n, busy, onAction }: Props) {
  const signOff = signOffKind(n)
  if (signOff) return <SignOffActions notification={n} kind={signOff} busy={busy} onAction={onAction} />

  if (n.waiting?.kind === 'paused_helper') {
    return <WaitingButtons buttons={n.waiting.buttons} disabled={busy} onCall={(call) => call.type === 'action' && onAction(call.action)} />
  }

  // Approving a secret request's notice hands over no secret: it is typed on its own card in the chat.
  if (n.waiting?.kind === 'secret') {
    return (
      <div className="a-card-actions">
        <Link to="/chat" className="a-btn">
          {n.waiting.buttons[0]?.label}
        </Link>
      </div>
    )
  }

  // A task to check is looked over on its own page. Clearing the notice is HQ's "Not now".
  if (cardKind(n) === 'task_check') {
    const later = n.waiting?.buttons.find((b) => b.call.type === 'action')
    const id = taskCheckId(n)
    return (
      <div className="a-card-actions">
        {later && (
          <button type="button" className="a-btn secondary" disabled={busy} onClick={() => onAction('reject')}>
            {later.label}
          </button>
        )}
        <Link to="/tasks" search={id ? { task: id } : {}} className="a-btn" onClick={id ? peekOnClick({ kind: 'task', id }) : undefined}>
          {t('tasks_check_it')}
        </Link>
      </div>
    )
  }

  // A helper at a screen HQ cannot read: looked at on the helper's own page.
  const id = helperIdOf(n)
  const words = t('inbox_open_it_to_see')
  return (
    <div className="a-card-actions">
      <button type="button" className="a-btn secondary" disabled={busy} onClick={() => onAction('dismiss')}>
        {t('inbox_clear')}
      </button>
      {id ? (
        <Link to="/helpers/$id" params={{ id }} className="a-btn" onClick={peekOnClick({ kind: 'helper', id })}>
          {words}
        </Link>
      ) : (
        <Link to="/helpers" className="a-btn">
          {words}
        </Link>
      )}
    </div>
  )
}
