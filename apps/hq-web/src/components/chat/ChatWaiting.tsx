import { t } from '~/strings'

/** The chat before HQ has answered: grey lines where the messages will be, or what went wrong and a way to ask again. */
export function ChatWaiting({ failed, onRetry }: { failed: boolean; onRetry?: () => void }) {
  if (failed) {
    return (
      <div className="hq-start" role="status">
        <p className="a-body a-muted">{t('chat_open_failed')}</p>
        {onRetry && (
          <button type="button" className="a-btn secondary compact" onClick={onRetry}>
            {t('web_try_again')}
          </button>
        )}
      </div>
    )
  }
  return (
    <div className="hq-chat-wait" role="status" aria-label={t('chat_opening')}>
      <span className="a-skel mine" />
      <span className="a-skel" />
      <span className="a-skel s" />
      <span className="a-skel t" />
    </div>
  )
}
