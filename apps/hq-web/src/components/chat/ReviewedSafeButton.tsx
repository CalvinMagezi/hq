import { useEffect, useState } from 'react'
import { submitReviewedSafe, type ThreadRefresh } from '~/lib/notificationsApi'
import { loadMessages } from '~/lib/threadApi'
import { t } from '~/strings'

export { submitReviewedSafe }

interface Props {
  threadId: string
  /** Id of the newest saved message actually rendered on screen when the owner taps. */
  through: string
  /** Never offer the button while a reply is still streaming. */
  streaming?: boolean
  onReviewed?: () => void
  onRefresh?: ThreadRefresh
}

/** Lets the owner clear taint after checking a card or reply; calls POST /api/chat/threads/{id}/reviewed. */
export function ReviewedSafeButton({ threadId, through, streaming = false, onReviewed, onRefresh }: Props) {
  const [busy, setBusy] = useState(false)
  const [doneThrough, setDoneThrough] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    setDoneThrough(null)
    setError(null)
  }, [threadId])

  if (streaming || !through.trim() || doneThrough === through) return null

  const submit = async () => {
    const tappedThrough = through
    setBusy(true)
    setError(null)
    try {
      const outcome = await submitReviewedSafe(threadId, tappedThrough, {
        refresh: onRefresh ? () => onRefresh() : loadMessages,
      })
      if (outcome.kind === 'ok') {
        setDoneThrough(tappedThrough)
        onReviewed?.()
      } else {
        setError(outcome.message)
      }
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
