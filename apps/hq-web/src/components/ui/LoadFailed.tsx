import { t } from '~/strings'

/** Something on the page did not load: what it was, and a way to ask again. Never shown beside an "it is empty" line. */
export function LoadFailed({ text, onRetry }: { text: string; onRetry?: () => void }) {
  return (
    <div className="a-loadfail" role="alert">
      <p className="a-body-sm">{text}</p>
      {onRetry && (
        <button type="button" className="a-btn compact secondary" onClick={onRetry}>
          {t('settings_try_again')}
        </button>
      )}
    </div>
  )
}
