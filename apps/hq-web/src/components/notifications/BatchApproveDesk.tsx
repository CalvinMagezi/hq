import { useState } from 'react'
import { approveLowRisk, isBatchable, type NotificationItem } from '~/lib/notificationsApi'
import { t, tn } from '~/strings'

/** The most cards one tap answers; the server refuses more. */
export const MAX_BATCH = 25

/** The one line a closed card in the list shows: what kind of ask, and its first fact. */
function lineOf(n: NotificationItem): string {
  const label = n.notice_words?.label ?? n.title
  const fact = n.metadata.approval?.summary?.[0]?.value
  return fact ? `${label}: ${fact}` : label
}

/**
 * Above the requests, when two or more plain approvals wait and every one is low risk (R0 or R1): one button
 * approves them together, with the list a tap away. The server marks which cards qualify and checks each again;
 * a card that loses something, must be read first, came after outside text or is R2 or R3 keeps its own card.
 */
export function BatchApproveDesk({ items, onDone }: { items: NotificationItem[]; onDone: () => void }) {
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const batch = items.filter(isBatchable).slice(0, MAX_BATCH)
  if (batch.length < 2 && !note) return null
  const approveAll = async () => {
    setBusy(true)
    try {
      const r = await approveLowRisk(batch.map((n) => n.id))
      setNote(r.skipped.length > 0 ? t('batch_approve_partial', { n: String(r.approved.length), left: String(r.skipped.length) }) : tn('batch_approve_done', r.approved.length))
      onDone()
    } catch {
      setNote(t('batch_approve_failed'))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="a-card needs" aria-label={t('batch_approve_title')} data-testid="batch-approve">
      <div className="a-card-head">
        <b>{note && batch.length < 2 ? t('batch_approve_title') : tn('batch_approve_waiting', batch.length)}</b>
      </div>
      <span className="a-muted">{note ?? t('batch_approve_body')}</span>
      {batch.length >= 2 && (
        <>
          <details>
            <summary>{t('batch_approve_show')}</summary>
            <ul>
              {batch.map((n) => (
                <li key={n.id}>{lineOf(n)}</li>
              ))}
            </ul>
          </details>
          <div className="a-card-actions">
            <button type="button" className="a-btn secondary" disabled={busy} onClick={() => void approveAll()}>
              {t('batch_approve_all', { n: String(batch.length) })}
            </button>
          </div>
        </>
      )}
    </section>
  )
}
