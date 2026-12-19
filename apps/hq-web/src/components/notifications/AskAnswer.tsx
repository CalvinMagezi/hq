import { useState } from 'react'
import { AskCard } from '~/components/ui/AskCard'
import { answerAsk, answerWords, openAsk, snoozeAsk, type AskAnswers, type AskMeta } from '~/lib/askApi'
import { answerErrorLine } from '~/lib/inboxCard'
import type { NotificationItem } from '~/lib/notificationsApi'
import { t } from '~/strings'

/** The ask an Inbox item holds while nobody has answered it, or null for anything else. */
export { openAsk }

function clock(epochSeconds: number): string {
  return new Date(epochSeconds * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
}

/** When a put-off ask returns, as a line; null when it is not put off or the time has passed. */
export function snoozedLine(ask: Pick<AskMeta, 'status' | 'snoozed_until'>, now: number = Date.now()): string | null {
  if (ask.status !== 'snoozed' || !ask.snoozed_until || ask.snoozed_until * 1000 <= now) return null
  return t('ask_back_at', { time: clock(ask.snoozed_until) })
}

/**
 * Answers an `ask_owner` question from the Inbox: sends the answers to the ask itself, never the notice, and tells the
 * list the item is done. A refusal (409) means it was answered or lapsed elsewhere; the card says so and stays.
 */
export function AskAnswer({
  notification,
  ask,
  onAnswered,
  onDismiss,
}: {
  notification: NotificationItem
  ask: AskMeta
  onAnswered: (id: string, choice: 'approve' | 'decline') => void
  /** Not answering: the existing dismiss on the notice, which tells HQ no answer is coming. */
  onDismiss?: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [receipt, setReceipt] = useState<string | null>(null)
  const [putOff, setPutOff] = useState<string | null>(snoozedLine(ask))

  const send = async (answers: AskAnswers) => {
    setBusy(true)
    setError(null)
    try {
      await answerAsk(ask.ask_id, answers)
      setReceipt(t('ask_answered', { answer: answerWords(ask, answers) }))
      onAnswered(notification.id, 'approve')
    } catch (e) {
      setError(answerErrorLine(e))
    } finally {
      setBusy(false)
    }
  }
  const notNow = async () => {
    setBusy(true)
    setError(null)
    try {
      const res = await snoozeAsk(ask.ask_id)
      setPutOff(res.snoozed_until ? t('ask_back_at', { time: clock(res.snoozed_until) }) : t('ask_back_later'))
    } catch (e) {
      setError(answerErrorLine(e))
    } finally {
      setBusy(false)
    }
  }
  if (receipt) {
    return (
      <p role="status" className="a-cap a-muted" data-testid="ask-receipt">
        {receipt}
      </p>
    )
  }
  return (
    <>
      {putOff && (
        <p role="status" className="a-cap a-muted" data-testid="ask-snoozed">
          {putOff}
        </p>
      )}
      <AskCard ask={ask} busy={busy} error={error} onSend={(a) => void send(a)} onNotNow={() => void notNow()} onDismiss={onDismiss} />
    </>
  )
}
