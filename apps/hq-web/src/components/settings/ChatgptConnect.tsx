import { useCallback, useEffect, useState } from 'react'
import type { FormEvent } from 'react'
import { AlertTriangle, Check, ExternalLink, Loader2 } from 'lucide-react'
import {
  cancelChatgpt,
  changeChatgpt,
  fetchChatgpt,
  fetchChatgptModels,
  isWaiting,
  pasteChatgpt,
  safeLink,
  signOutChatgpt,
  startChatgpt,
  type ChatgptModel,
  type ChatgptState,
} from '~/lib/chatgptApi'
import { hasWebToken } from '~/lib/hqAuth'
import { t } from '~/strings'

const POLL_MS = 2000

interface SwitchProps {
  id: string
  title: string
  line: string
  on: boolean
  onChange: (on: boolean) => void
}

function SwitchRow({ id, title, line, on, onChange }: SwitchProps) {
  return (
    <div className="a-li">
      <div className="a-li-main">
        <b id={id}>{title}</b>
        <span>{line}</span>
      </div>
      <button type="button" role="switch" className="a-sw" aria-checked={on} aria-labelledby={id} onClick={() => onChange(!on)} />
    </div>
  )
}

/**
 * Answer with your own ChatGPT plan. You sign in on ChatGPT in your own browser and HQ keeps the
 * tokens. A browser on HQ's computer finishes by itself. Anywhere else the last page does not load,
 * and its address is pasted here.
 */
export function ChatgptConnect({ onOpen }: { onOpen?: () => void }) {
  const owner = hasWebToken()
  const [state, setState] = useState<ChatgptState | null>(null)
  const [answer, setAnswer] = useState(true)
  const [background, setBackground] = useState(true)
  const [pasted, setPasted] = useState('')
  const [models, setModels] = useState<ChatgptModel[]>([])
  const [error, setError] = useState<string | null>(null)
  const [outLine, setOutLine] = useState<string | null>(null)

  const refresh = useCallback(() => fetchChatgpt().then(setState).catch(() => undefined), [])
  useEffect(() => {
    if (owner) void refresh()
  }, [owner, refresh])
  useEffect(() => {
    if (!isWaiting(state)) return
    const timer = setInterval(() => void refresh(), POLL_MS)
    return () => clearInterval(timer)
  }, [state, refresh])
  const connected = Boolean(state?.connected) && !isWaiting(state)
  useEffect(() => {
    if (!connected) return
    fetchChatgptModels().then(setModels).catch(() => undefined)
  }, [connected])

  if (!owner) return null

  const run = async (call: typeof fetchChatgpt, failed: string) => {
    setError(null)
    setOutLine(null)
    try {
      const next = await call()
      setState(next)
      return next
    } catch {
      setError(failed)
      return null
    }
  }
  const start = () => {
    setPasted('')
    void run(() => startChatgpt(answer, background), t('chatgpt_start_failed'))
  }
  const change = (c: { model?: string; answer?: boolean; background?: boolean }) =>
    void run(() => changeChatgpt(c), t('chatgpt_change_failed'))
  const finish = (e: FormEvent) => {
    e.preventDefault()
    if (pasted.trim()) void run(() => pasteChatgpt(pasted), t('chatgpt_start_failed'))
  }
  const signOut = async () => {
    const out = await run(signOutChatgpt, t('chatgpt_change_failed'))
    if (out) setOutLine(t(out.withdrawn === false ? 'chatgpt_signed_out_unconfirmed' : 'chatgpt_signed_out'))
  }

  const phase = state?.phase ?? 'idle'
  const link = safeLink(state?.authorize_url)
  const listed = models.length === 0 || models.some((m) => m.id === state?.model)

  return (
    <div className="a-field" aria-live="polite">
      <b className="a-field-label">{t('chatgpt_title')}</b>

      {phase === 'waiting' && (
        <div className="flex flex-col gap-2">
          {link && (
            <a className="a-btn block" href={link} target="_blank" rel="noopener noreferrer">
              <ExternalLink className="a-ic" aria-hidden="true" />
              {t('chatgpt_open')}
            </a>
          )}
          <p className="a-body-sm a-muted">
            <Loader2 className="a-ic animate-spin inline" aria-hidden="true" /> {t('chatgpt_waiting')}
          </p>
          <form onSubmit={finish} className="a-field">
            <p className="a-body-sm a-muted">{t('chatgpt_paste_line')}</p>
            <label className="a-field-label" htmlFor="hq-chatgpt-paste">
              {t('chatgpt_paste_label')}
            </label>
            <input
              id="hq-chatgpt-paste"
              className="a-input a-mono"
              value={pasted}
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => setPasted(e.target.value)}
            />
            {state?.rejected && (
              <span role="alert" className="a-field-msg" style={{ color: 'var(--warn)' }}>
                {state.rejected.message} {state.rejected.next}
              </span>
            )}
            <button type="submit" className="a-btn secondary" disabled={!pasted.trim()}>
              {t('chatgpt_paste_button')}
            </button>
          </form>
          <button type="button" className="a-btn secondary" onClick={() => void run(cancelChatgpt, t('chatgpt_change_failed'))}>
            {t('chatgpt_cancel')}
          </button>
        </div>
      )}

      {phase === 'checking' && (
        <p className="a-body-sm">
          <Loader2 className="a-ic animate-spin inline" aria-hidden="true" /> {t('chatgpt_checking')}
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
          <button type="button" className="a-btn" onClick={start}>
            {t('chatgpt_try_again')}
          </button>
        </div>
      )}

      {(phase === 'idle' || phase === 'done') && !connected && (
        <div className="flex flex-col gap-2">
          <p className="a-body-sm a-muted">{t('chatgpt_line')}</p>
          <div className="a-set">
            <SwitchRow id="hq-chatgpt-answer" title={t('chatgpt_answer')} line={t('chatgpt_answer_line')} on={answer} onChange={setAnswer} />
            <SwitchRow
              id="hq-chatgpt-background"
              title={t('chatgpt_background')}
              line={t('chatgpt_background_line')}
              on={background}
              onChange={setBackground}
            />
          </div>
          <button type="button" className="a-btn block" onClick={start}>
            {t('chatgpt_connect')}
          </button>
        </div>
      )}

      {(phase === 'idle' || phase === 'done') && connected && state && (
        <div className="flex flex-col gap-2">
          <p role="status" className="a-body-sm flex items-start gap-1.5">
            <Check className="w-4 h-4 flex-shrink-0" aria-hidden="true" />
            <span>
              {t('chatgpt_connected')} {state.email ? `${t('chatgpt_connected_as', { email: state.email })} ` : ''}
              {state.answering && state.model ? t('chatgpt_answers_with', { model: state.model }) : t('chatgpt_not_answering')}
            </span>
          </p>
          <label className="a-field-label" htmlFor="hq-chatgpt-model">
            {t('chatgpt_model_label')}
          </label>
          <select id="hq-chatgpt-model" className="a-input" value={state.model ?? ''} onChange={(e) => change({ model: e.target.value })}>
            {!listed || models.length === 0 ? <option value={state.model ?? ''}>{state.model}</option> : null}
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
          <div className="a-set">
            <SwitchRow
              id="hq-chatgpt-answer"
              title={t('chatgpt_answer')}
              line={t('chatgpt_answer_line')}
              on={state.answering}
              onChange={(on) => change({ answer: on })}
            />
            <SwitchRow
              id="hq-chatgpt-background"
              title={t('chatgpt_background')}
              line={t('chatgpt_background_line')}
              on={state.background}
              onChange={(on) => change({ background: on })}
            />
          </div>
          {safeLink(state.usage_url) && (
            <a className="a-btn secondary block" href={state.usage_url} target="_blank" rel="noopener noreferrer">
              <ExternalLink className="a-ic" aria-hidden="true" />
              {t('chatgpt_usage')}
            </a>
          )}
          {onOpen && (
            <button type="button" className="a-btn block" onClick={onOpen}>
              {t('chatgpt_open_hq')}
            </button>
          )}
          <button type="button" className="a-btn secondary" onClick={start}>
            {t('chatgpt_sign_in_again')}
          </button>
          <button type="button" className="a-btn secondary" onClick={() => void signOut()}>
            {t('chatgpt_sign_out')}
          </button>
        </div>
      )}

      {error && (
        <p role="alert" className="a-field-msg" style={{ color: 'var(--warn)' }}>
          {error}
        </p>
      )}
      {outLine && (
        <p role="status" className="a-body-sm">
          {outLine}
        </p>
      )}
    </div>
  )
}
