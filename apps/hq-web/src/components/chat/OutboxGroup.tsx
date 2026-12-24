import { t } from '~/strings'
import { lineFor, type OutboxEntry, type OutboxLineState } from '~/lib/outbox'

interface Props {
  entries: OutboxEntry[]
  state: OutboxLineState
  inHub: boolean
  /** "Sending {n} of {m}" while the drain runs; the entry it is on. */
  sending?: { n: number; m: number; client_id: string }
  /** A reply is running in this chat, so what waits goes out when it ends. */
  behindReply?: boolean
  textOf: (entry: OutboxEntry) => string
  onRemove: (clientId: string) => void
  onSendNow: (clientId: string) => void
}

export function OutboxGroup({ entries, state, inHub, sending, behindReply, textOf, onRemove, onSendNow }: Props) {
  if (entries.length === 0) return null
  return (
    <section aria-label={t('outbox_heading')}>
      <h3 className="a-grp">
        {t('outbox_heading')} <em className="a-count">{entries.length}</em>
      </h3>
      {entries.map((e) => (
        <div className="a-li" key={e.client_id}>
          <div className="a-li-main">
            <b>{textOf(e)}</b>
            <span className="hq-outbox-line">
              {e.waited
                ? t('fail_send_message_waited')
                : sending?.client_id === e.client_id
                  ? t('outbox_sending', { n: sending.n, m: sending.m })
                  : behindReply && state === 'next'
                    ? t('outbox_line_behind_reply')
                    : lineFor(state, inHub)}
            </span>
          </div>
          <div className="a-li-trail">
            {e.waited && (
              <button type="button" className="a-btn compact quiet" onClick={() => onSendNow(e.client_id)}>
                {t('outbox_send_now')}
              </button>
            )}
            <button type="button" className="a-btn compact quiet" onClick={() => onRemove(e.client_id)}>
              {t('outbox_remove')}
            </button>
          </div>
        </div>
      ))}
    </section>
  )
}
