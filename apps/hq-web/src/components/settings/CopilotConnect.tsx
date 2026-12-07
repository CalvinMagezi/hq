import { useCallback, useEffect, useState } from 'react'
import { AlertTriangle, Check, ExternalLink, Loader2 } from 'lucide-react'
import {
  cancelCopilot,
  fetchCopilot,
  hostLooksRight,
  isWaiting,
  remaining,
  signOutCopilot,
  startCopilot,
  type CopilotState,
} from '~/lib/copilotApi'
import { hasWebToken } from '~/lib/hqAuth'
import { t } from '~/strings'

const POLL_MS = 2000

/**
 * Connect a GitHub Copilot seat with a short code: a personal plan or an organization's seat.
 * The person enters the code on github.com in their own browser; the server waits for GitHub and
 * keeps the token, so this page never holds it. A failure shows the server's own two lines: what
 * happened, and the one thing to do next.
 */
export function CopilotConnect({ onOpen }: { onOpen?: () => void }) {
  const owner = hasWebToken()
  const [state, setState] = useState<CopilotState | null>(null)
  const [host, setHost] = useState('')
  const [company, setCompany] = useState(false)
  const [error, setError] = useState(false)
  const [outLine, setOutLine] = useState<string | null>(null)

  const refresh = useCallback(() => fetchCopilot().then(setState).catch(() => undefined), [])
  useEffect(() => {
    if (owner) void refresh()
  }, [owner, refresh])
  useEffect(() => {
    if (!isWaiting(state)) return
    const timer = setInterval(() => void refresh(), POLL_MS)
    return () => clearInterval(timer)
  }, [state, refresh])

  if (!owner) return null
  const hostBad = company && !hostLooksRight(host)

  const start = async () => {
    setError(false)
    setOutLine(null)
    try {
      setState(await startCopilot(company ? host : ''))
    } catch {
      setError(true)
    }
  }
  const cancel = async () => setState(await cancelCopilot().catch(() => state))
  const signOut = async () => {
    const out = await signOutCopilot().catch(() => null)
    if (out) setOutLine(t(out.still_set_by_environment ? 'copilot_signed_out_env' : 'copilot_signed_out'))
    await refresh()
  }

  const phase = state?.phase ?? 'idle'
  const left = remaining(state?.expires_in)
  const connected = state?.connected && phase !== 'code' && phase !== 'checking' && phase !== 'failed'

  return (
    <div className="a-field" aria-live="polite">
      <b className="a-field-label">{t('copilot_title')}</b>

      {phase === 'code' && (
        <div className="flex flex-col gap-2">
          <p className="a-body-sm">{t('copilot_code_title')}</p>
          <p className="a-mono" style={{ fontSize: '2rem', letterSpacing: '0.12em' }} data-testid="copilot-code">
            {state?.user_code}
          </p>
          <a className="a-btn block" href={state?.verification_uri} target="_blank" rel="noopener noreferrer">
            <ExternalLink className="a-ic" aria-hidden="true" />
            {t('copilot_open_github')}
          </a>
          <p className="a-body-sm a-muted">
            <Loader2 className="a-ic animate-spin inline" aria-hidden="true" /> {t('copilot_waiting')}
          </p>
          <p className="a-cap a-muted">{t(left.unit === 'm' ? 'copilot_code_ends_minutes' : 'copilot_code_ends_seconds', { n: left.n })}</p>
          <button type="button" className="a-btn secondary" onClick={() => void cancel()}>
            {t('copilot_cancel')}
          </button>
        </div>
      )}

      {phase === 'checking' && (
        <p className="a-body-sm">
          <Loader2 className="a-ic animate-spin inline" aria-hidden="true" /> {t('copilot_checking')}
        </p>
      )}

      {phase === 'failed' && (
        <div className="flex flex-col gap-2">
          <p role="alert" className="a-body-sm flex items-start gap-1.5" style={{ color: 'var(--warn)' }}>
            <AlertTriangle className="w-4 h-4 flex-shrink-0" aria-hidden="true" />
            <span>
              {state?.message} {state?.next}
            </span>
          </p>
          <button type="button" className="a-btn" disabled={hostBad} onClick={() => void start()}>
            {t('copilot_try_again')}
          </button>
        </div>
      )}

      {(phase === 'idle' || phase === 'done') && (
        <div className="flex flex-col gap-2">
          {connected ? (
            <p role="status" className="a-body-sm flex items-start gap-1.5">
              <Check className="w-4 h-4 flex-shrink-0" aria-hidden="true" />
              <span>
                {state?.source === 'environment' ? t('copilot_connected_env') : t('copilot_connected')}
                {state?.line ? ` ${state.line}` : ''}
                {state?.model ? ` ${t('copilot_answers_with', { model: state.model })}` : ''}
              </span>
            </p>
          ) : (
            <p className="a-body-sm a-muted">{t('copilot_line')}</p>
          )}
          {company || state?.host ? (
            <div className="a-field">
              <label className="a-field-label" htmlFor="hq-copilot-host">
                {t('copilot_host_label')}
              </label>
              <input
                id="hq-copilot-host"
                className="a-input a-mono"
                value={company ? host : (state?.host ?? '')}
                placeholder={t('copilot_host_placeholder')}
                autoComplete="off"
                spellCheck={false}
                onChange={(e) => {
                  setCompany(true)
                  setHost(e.target.value)
                }}
              />
              <span className="a-field-msg">{hostBad ? t('copilot_host_bad') : t('copilot_host_help')}</span>
            </div>
          ) : (
            <button type="button" className="a-btn secondary" onClick={() => setCompany(true)}>
              {t('copilot_company_toggle')}
            </button>
          )}
          <button type="button" className="a-btn block" disabled={hostBad} onClick={() => void start()}>
            {connected ? t('copilot_sign_in_again') : t('copilot_connect')}
          </button>
          {connected && onOpen && (
            <button type="button" className="a-btn secondary block" onClick={onOpen}>
              {t('copilot_open_hq')}
            </button>
          )}
          {connected && state?.source === 'signin' && (
            <button type="button" className="a-btn secondary" onClick={() => void signOut()}>
              {t('copilot_sign_out')}
            </button>
          )}
        </div>
      )}

      {error && (
        <p role="alert" className="a-field-msg" style={{ color: 'var(--warn)' }}>
          {t('copilot_start_failed')}
        </p>
      )}
      {outLine && <p role="status" className="a-body-sm">{outLine}</p>}
    </div>
  )
}
