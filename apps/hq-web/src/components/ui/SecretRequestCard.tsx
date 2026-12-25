import { useState, type FormEvent } from 'react'
import { Check, Eye, EyeOff, KeyRound, X } from 'lucide-react'
import { t } from '~/strings'
import {
  cancelSecretRequest,
  fulfillSecretRequest,
  lockboxAccounts,
  secretReceiptText,
  type PendingSecretRequest,
  type SecretResolution,
} from '~/lib/secretsApi'

export interface SecretRequestCardProps {
  request: PendingSecretRequest
  onResolved?: (resolution: SecretResolution) => void
}

/**
 * Zero-knowledge secret intake card rendered inline in Web chat and in the Inbox.
 * Submits directly to `POST /api/secrets/fulfill/:id`, immediately clears local React state,
 * and replaces itself with a permanent metadata-only receipt.
 */
export function SecretRequestCard({ request, onResolved }: SecretRequestCardProps) {
  const [values, setValues] = useState<Record<string, string>>({})
  const [revealed, setRevealed] = useState<Record<string, boolean>>({})
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [receipt, setReceipt] = useState<SecretResolution | null>(null)

  const clearLocalSecrets = () => {
    setValues({})
    setRevealed({})
  }

  if (receipt) {
    return (
      <section
        className="a-card"
        data-testid="secret-request-receipt"
        aria-label={t('secret_receipt_label')}
      >
        <div className="flex items-center gap-2 text-xs">
          {receipt.status === 'delivered' ? (
            <Check className="a-ic sm shrink-0" aria-hidden="true" />
          ) : (
            <X className="a-ic sm shrink-0" aria-hidden="true" />
          )}
          <span className="min-w-0 break-words">{secretReceiptText(receipt)}</span>
        </div>
      </section>
    )
  }

  const missingRequired = request.vars.some(
    (v) => !v.optional && !(values[v.name] ?? '').trim(),
  )
  const hasAnyValue = request.vars.some((v) => Boolean(values[v.name]))
  const canSubmit = !busy && !missingRequired && hasAnyValue

  // For the Lockbox the server's line already says what it is and the only places it may go.
  const targetLine = request.target_kind === 'lockbox' ? request.env_file : t('secret_request_target', { host: request.host, path: request.cwd ? `${request.cwd}/${request.env_file}` : request.env_file })

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setBusy(true)
    setError(null)
    const payload: Record<string, string> = {}
    for (const v of request.vars) {
      const val = values[v.name]
      if (val) payload[v.name] = val
    }
    try {
      const resolution = await fulfillSecretRequest(request.request_id, payload)
      clearLocalSecrets()
      setReceipt(resolution)
      onResolved?.(resolution)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('secret_request_deliver_failed'))
    } finally {
      for (const k of Object.keys(payload)) {
        payload[k] = ''
      }
      setBusy(false)
    }
  }

  const handleCancel = async () => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      const resolution = await cancelSecretRequest(request.request_id)
      clearLocalSecrets()
      setReceipt(resolution)
      onResolved?.(resolution)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('secret_request_cancel_failed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <section
      className="a-card is-approval"
      data-testid="secret-request-card"
      aria-label={t('secret_request_title')}
    >
      <div className="flex items-center gap-2 mb-1">
        <KeyRound className="a-ic sm shrink-0" aria-hidden="true" />
        <b className="text-xs">{t('secret_request_title')}</b>
      </div>
      <p className="text-xs font-mono break-all a-muted mb-1" data-testid="secret-target">
        {targetLine}
      </p>
      {lockboxAccounts(request).map((line) => (
        <p key={line} className="text-xs font-mono break-all a-muted mb-1" data-testid="secret-account">
          {line}
        </p>
      ))}
      <p className="text-xs mb-3" data-testid="secret-reason">
        {request.reason}
      </p>

      <form onSubmit={(e) => void handleSubmit(e)} autoComplete="off" className="space-y-2">
        {request.vars.map((v) => {
          const isRevealed = Boolean(revealed[v.name])
          const inputId = `secret-${request.request_id}-${v.name}`
          return (
            <div key={v.name} className="space-y-1">
              <label htmlFor={inputId} className="flex items-center gap-1.5 text-xs font-medium">
                <code>{v.name}</code>
                {v.label && <span className="a-muted">({v.label})</span>}
                {v.optional && <span className="a-muted text-[11px]">{t('secret_request_optional')}</span>}
              </label>
              <div className="flex items-center gap-1.5">
                <input
                  id={inputId}
                  name={v.name}
                  type={isRevealed ? 'text' : 'password'}
                  autoComplete="off"
                  spellCheck={false}
                  disabled={busy}
                  value={values[v.name] ?? ''}
                  onChange={(e) =>
                    setValues((prev) => ({ ...prev, [v.name]: e.target.value }))
                  }
                  placeholder={v.optional ? t('secret_request_placeholder_optional') : t('secret_request_placeholder')}
                  className="a-input flex-1 min-w-0 font-mono text-xs"
                  data-testid={`secret-input-${v.name}`}
                />
                <button
                  type="button"
                  className="a-btn quiet compact"
                  disabled={busy}
                  aria-label={isRevealed ? t('secret_request_hide', { name: v.name }) : t('secret_request_show', { name: v.name })}
                  onClick={() =>
                    setRevealed((prev) => ({ ...prev, [v.name]: !prev[v.name] }))
                  }
                >
                  {isRevealed ? (
                    <EyeOff className="a-ic sm" aria-hidden="true" />
                  ) : (
                    <Eye className="a-ic sm" aria-hidden="true" />
                  )}
                </button>
              </div>
            </div>
          )
        })}

        {error && (
          <p className="text-xs" style={{ color: 'var(--danger, #dc2626)' }} role="alert">
            {error}
          </p>
        )}

        <div className="a-dlg-actions pt-1">
          <button
            type="button"
            className="a-btn secondary"
            disabled={busy}
            onClick={() => void handleCancel()}
          >
            {t('secret_request_cancel')}
          </button>
          <button type="submit" className="a-btn" disabled={!canSubmit}>
            {busy ? t('secret_request_delivering') : t('secret_request_deliver')}
          </button>
        </div>
      </form>
    </section>
  )
}
