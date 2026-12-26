import { useCallback, useEffect, useState } from 'react'
import type { ErrorComponentProps } from '@tanstack/react-router'
import { hqAnswers, useSharedConnection } from '~/lib/connection'
import { reportFault } from '~/lib/faults'
import { isStaleBuildError, recoverPage, type Recovery } from '~/lib/staleBuild'
import { t } from '~/strings'

/**
 * A page that failed. If an update replaced its code, one reload fixes it. If HQ cannot be reached, the page says so and
 * opens by itself when HQ is back. Anything else is a fault in the page: its message is there to read out or copy.
 */
export function RouteError({ error }: ErrorComponentProps) {
  const codeMissing = isStaleBuildError(error)
  const [found, setFound] = useState<Recovery | null>(codeMissing ? null : 'broken')
  const connection = useSharedConnection()
  const look = useCallback(() => void recoverPage().then(setFound), [])
  useEffect(() => {
    if (codeMissing) look()
    else reportFault(error)
  }, [codeMissing, look, error])
  useEffect(() => {
    if (found === 'down' && hqAnswers(connection)) look()
  }, [found, connection, look])
  if (found === null || found === 'reloading') return null
  const down = found === 'down'
  return (
    <div className="a-empty" role="alert">
      <p>{down ? t('page_down') : t('page_broken')}</p>
      <button type="button" className="a-btn secondary" onClick={down ? look : () => window.location.reload()}>
        {down ? t('settings_try_again') : t('web_reload')}
      </button>
      {!down && (
        <details>
          <summary className="a-link">{t('page_broken_details')}</summary>
          <pre className="whitespace-pre-wrap break-words a-body-sm">{error instanceof Error ? error.message : String(error)}</pre>
        </details>
      )}
    </div>
  )
}
