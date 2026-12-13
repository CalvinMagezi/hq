import { useState } from 'react'
import { markThreadReviewed } from '~/lib/notificationsApi'
import { t } from '~/strings'

interface Props {
  threadId: string
  onReviewed?: () => void
}

/** Lets the owner clear taint after checking a card or reply; calls POST /api/chat/threads/{id}/reviewed. */
export function ReviewedSafeButton({ threadId, onReviewed }: Props) {
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState(false)
  const [error, setError] = useState<string | null>(null)

  if (done) return null

  const submit = async () => {
    setBusy(true)
    setError(null)
    try {
      await markThreadReviewed(threadId)
      setDone(true)
      onReviewed?.()
    } catch (e) {
      setError(e instanceof Error ? e.message : t('notice_action_try_again'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <button
        type="button"
        className="a-btn secondary compact"
        disabled={busy}
        aria-busy={busy || undefined}
        data-testid="reviewed-safe-btn"
        onClick={() => void submit()}
      >
        {t('chat_reviewed_safe')}
      </button>
      {error && (
        <span role="alert" className="text-xs a-warn-t" data-testid="reviewed-safe-error">
          {error}
        </span>
      )}
    </span>
  )
}
