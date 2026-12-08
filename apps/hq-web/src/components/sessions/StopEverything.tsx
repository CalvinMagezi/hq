import { t } from '~/strings'
import { useState } from 'react'
import { CheckCircle2, OctagonX } from 'lucide-react'
import { stopComplete, stopEverythingApi, type StopEverythingResult } from '~/lib/stopEverything'
import { ErrorText } from './ErrorText'
import { Sheet } from '../ui/Sheet'

/** The Stop everything button for the Helpers page head: always there, one tap to the sheet. */
export function StopEverythingButton({ onClick }: { onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="a-ib sm" style={{ color: 'var(--danger)' }} aria-label={t('stop_everything_act')} title={t('stop_everything_act')}>
      <OctagonX className="a-ic" aria-hidden="true" />
    </button>
  )
}

/** Asks once, does it, and says what it did. `onStopped` lets the page refresh what it shows. */
export function StopEverythingDialog({ onClose, onStopped }: { onClose: () => void; onStopped: () => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [result, setResult] = useState<StopEverythingResult | null>(null)
  const close = () => {
    if (!busy) onClose()
  }

  const stop = async () => {
    setBusy(true)
    setError(null)
    try {
      setResult(await stopEverythingApi.press())
      onStopped()
    } catch (e) {
      setError(e instanceof Error ? e.message : t('stop_everything_failed'))
    } finally {
      setBusy(false)
    }
  }

  const complete = result ? stopComplete(result) : false
  const footer = result ? (
    <>
      {!complete && (
        <button type="button" onClick={() => void stop()} disabled={busy} className="a-btn secondary">
          {t('stop_everything_try_again')}
        </button>
      )}
      <button type="button" onClick={close} className="a-btn">
        {t('stop_everything_done')}
      </button>
    </>
  ) : (
    <>
      <button type="button" onClick={close} disabled={busy} className="a-btn secondary">
        {t('stop_everything_keep')}
      </button>
      <button type="button" onClick={() => void stop()} disabled={busy} aria-busy={busy || undefined} className="a-btn danger">
        {busy ? t('confirm_busy_stopping') : t('stop_everything_act')}
      </button>
    </>
  )

  return (
    <Sheet title={t('stop_everything_title')} onClose={close} busy={busy} footer={footer}>
      {result ? (
        <div role="status" className="flex items-start gap-2 a-body-sm">
          {complete ? <CheckCircle2 className="a-ic shrink-0" aria-hidden="true" /> : <OctagonX className="a-ic shrink-0 a-warn-t" aria-hidden="true" />}
          <p className="min-w-0 break-words">{result.summary}</p>
        </div>
      ) : (
        <div className="flex flex-col gap-4">
          <p className="a-body-sm">{t('stop_everything_body')}</p>
          {error && <ErrorText>{error}</ErrorText>}
        </div>
      )}
    </Sheet>
  )
}
