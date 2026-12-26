import { failWords } from '~/lib/failWords'
import { t, type StringKey } from '~/strings'

/** A Settings page that could not load: what failed, then HQ's reason or that it did not answer. */
export function LoadFailed({ words = 'settings_failed_safety', error, onRetry }: { words?: StringKey; error: unknown; onRetry?: () => void }) {
  return (
    <div className="a-card" role="status">
      <b>{t(words)}</b>
      <span className="a-muted">{failWords(error)}</span>
      {onRetry && (
        <button type="button" className="a-btn secondary" onClick={onRetry}>
          {t('settings_try_again')}
        </button>
      )}
    </div>
  )
}
