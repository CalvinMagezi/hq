import { useState } from 'react'
import { t } from '~/strings'
import {
  buildAnswers,
  initialDraft,
  pickOption,
  pickOther,
  readyToSend,
  typeOther,
  WEB_MAX_QUESTIONS,
  type AskAnswers,
  type AskDraft,
  type AskMeta,
  type AskQuestion,
} from '~/lib/askApi'

/** The risk tier in the same plain words the phone notice uses. */
function riskWords(risk: AskMeta['risk']): string | null {
  switch (risk) {
    case 'R0':
      return t('notice_tier_r0')
    case 'R1':
      return t('notice_tier_r1')
    case 'R2':
      return t('notice_tier_r2')
    case 'R3':
      return t('notice_tier_r3')
    default:
      return null
  }
}

export interface AskCardProps {
  ask: AskMeta
  busy?: boolean
  error?: string | null
  /** The card starts from this draft (a test, or an answer that failed and is sent again). */
  defaultDraft?: AskDraft
  onSend: (answers: AskAnswers) => void
  /** Not now: the ask stays open and comes back later. Absent when the card cannot be put off. */
  onNotNow?: () => void
  /** Not answering: HQ is told no answer is coming and carries on without one. */
  onDismiss?: () => void
}

/**
 * One structured question from HQ: radio or checkbox rows, HQ's pick preselected and starred, a line on what each
 * option does, Other with the owner's own words, then Not now and Send. Sits next to `ApprovalCard`, which answers a
 * yes or no to one exact call; this answers a choice HQ cannot make alone. A sign-in waiting for the owner's phone
 * is drawn as its number and two buttons instead.
 */
export function AskCard({ ask, busy, error, defaultDraft, onSend, onNotNow, onDismiss }: AskCardProps) {
  const questions = ask.questions.slice(0, WEB_MAX_QUESTIONS)
  const [draft, setDraft] = useState<AskDraft>(() => defaultDraft ?? initialDraft({ questions }))
  const ready = readyToSend({ questions }, draft)
  const risk = riskWords(ask.risk)
  const send = () => {
    if (busy || !ready) return
    onSend(buildAnswers({ questions }, draft))
  }
  if (ask.sign_in) {
    return <SignInCard ask={ask} busy={busy} error={error} onSend={onSend} />
  }
  return (
    <section className="a-card is-ask" aria-label={ask.title} data-testid="ask-card">
      {risk && (
        <span className="a-cap a-muted" data-testid="ask-risk">
          {risk}
        </span>
      )}
      {ask.context && (
        <p className="a-body-sm" data-testid="ask-context">
          {ask.context}
        </p>
      )}
      {questions.map((q) => (
        <AskQuestionBlock key={q.id} q={q} draft={draft} disabled={Boolean(busy)} onDraft={setDraft} />
      ))}
      {typeof ask.confidence === 'number' && (
        <p className="a-cap a-muted" data-testid="ask-confidence">
          {t('ask_confidence', { percent: Math.round(Math.max(0, Math.min(1, ask.confidence)) * 100) })}
        </p>
      )}
      <div className="a-card-actions">
        {onNotNow && (
          <button type="button" className="a-btn secondary" disabled={busy} data-testid="ask-not-now" onClick={onNotNow}>
            {t('ask_not_now')}
          </button>
        )}
        <button type="button" className="a-btn" disabled={busy || !ready} aria-busy={busy || undefined} data-testid="ask-send" onClick={send}>
          {busy ? t('ask_sending') : t('ask_send')}
        </button>
        {onDismiss && (
          <button type="button" className="a-btn quiet compact" disabled={busy} data-testid="ask-dismiss" onClick={onDismiss}>
            {t('ask_dismiss')}
          </button>
        )}
      </div>
      {error && <p role="alert">{error}</p>}
    </section>
  )
}

/**
 * A sign-in HQ is driving that waits for the owner's phone: what to do, the number to type, and the two things HQ can
 * do about it, each one tap. Approving happens in the authenticator app, never here, so there is nothing to send.
 */
function SignInCard({ ask, busy, error, onSend }: Pick<AskCardProps, 'ask' | 'busy' | 'error' | 'onSend'>) {
  const q = ask.questions[0]
  if (!q) return null
  const tap = (option: string) => onSend(buildAnswers({ questions: [q] }, pickOption(initialDraft({ questions: [q] }), q, option)))
  return (
    <section className="a-card is-ask" aria-label={ask.title} data-testid="ask-card">
      <p className="a-body hq-signin-do">{q.question}</p>
      {ask.sign_in?.number && (
        <p className="a-display" data-testid="ask-sign-in-number">
          {ask.sign_in.number}
        </p>
      )}
      {ask.context && (
        <p className="a-body-sm a-muted" data-testid="ask-context">
          {ask.context}
        </p>
      )}
      <div className="a-card-actions" role="group" aria-busy={busy || undefined}>
        {q.options.map((o) => (
          <button key={o.id} type="button" className="a-btn secondary" disabled={busy} data-testid={`ask-tap-${o.id}`} onClick={() => tap(o.id)}>
            {o.label}
          </button>
        ))}
      </div>
      {error && <p role="alert">{error}</p>}
    </section>
  )
}

function AskQuestionBlock({
  q,
  draft,
  disabled,
  onDraft,
}: {
  q: AskQuestion
  draft: AskDraft
  disabled: boolean
  onDraft: (next: AskDraft) => void
}) {
  const pick = draft[q.id] ?? { picked: [], other: false, text: '' }
  const name = `ask-${q.id}`
  const type = q.multi ? 'checkbox' : 'radio'
  return (
    <fieldset className="l-stack" data-testid={`ask-q-${q.id}`}>
      <legend className="text-xs font-semibold">
        {q.header && <span className="a-cap a-muted">{q.header} · </span>}
        {q.question}
      </legend>
      {q.options.map((o) => {
        const on = pick.picked.includes(o.id)
        return (
          <label key={o.id} className={`l-choice ${on ? 'is-on' : ''}`}>
            <input
              type={type}
              name={name}
              checked={on}
              disabled={disabled}
              onChange={() => onDraft(pickOption(draft, q, o.id))}
            />
            <span className="a-body-sm">
              {o.label}
              {o.recommended && (
                <small className="a-cap block" data-testid="ask-recommended">
                  <span aria-hidden="true">★</span> {t('ask_recommended')}
                </small>
              )}
              {o.description && <small className="a-cap a-muted block">{o.description}</small>}
              {o.consequence && (
                <small className="a-cap a-muted block" data-testid="ask-consequence">
                  {o.consequence}
                </small>
              )}
            </span>
          </label>
        )
      })}
      <label className={`l-choice ${pick.other ? 'is-on' : ''}`}>
        <input
          type={type}
          name={name}
          checked={pick.other}
          disabled={disabled}
          data-testid={`ask-other-${q.id}`}
          onChange={() => onDraft(pickOther(draft, q))}
        />
        <span className="a-body-sm">{t('ask_other')}</span>
      </label>
      {pick.other && (
        <input
          type="text"
          className="a-input"
          value={pick.text}
          maxLength={500}
          disabled={disabled}
          placeholder={t('ask_other_placeholder')}
          aria-label={t('ask_other_placeholder')}
          data-testid={`ask-other-text-${q.id}`}
          onChange={(e) => onDraft(typeOther(draft, q.id, e.target.value))}
        />
      )}
    </fieldset>
  )
}
