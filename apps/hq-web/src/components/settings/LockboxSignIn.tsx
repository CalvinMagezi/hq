import { type BrowserChoice, type SignInRun } from '~/lib/lockboxApi'
import { t } from '~/strings'

/** What the owner sees under a login after pressing "Sign in". `run` is null while HQ is still looking. */
export interface SignInShown {
  name: string
  run: SignInRun | null
  error: string | null
}

export function LockboxSignIn({ shown, busy, onAnswer, onChoose, onClose }: {
  shown: SignInShown
  busy: boolean
  /** The owner's answer to the card, by its id. */
  onAnswer: (card: string, yes: boolean) => void
  onChoose: (where: BrowserChoice) => void
  onClose: () => void
}) {
  const { run, error } = shown
  const close = (
    <button type="button" className="a-btn quiet self-start" onClick={onClose}>
      {t('lockbox_sign_in_close')}
    </button>
  )
  if (error) {
    return (
      <div className="a-card" role="alert" data-testid="lockbox-sign-in">
        <span className="a-warn-t">{error}</span>
        {close}
      </div>
    )
  }
  if (!run || run.state === 'signing_in') {
    return (
      <div className="a-card" role="status" data-testid="lockbox-sign-in">
        <span>{t(run ? 'lockbox_signing_in' : 'lockbox_sign_in_looking')}</span>
      </div>
    )
  }
  if (run.state === 'waiting') {
    return (
      <div className="a-card" role="status" data-testid="lockbox-sign-in">
        <b>{run.title}</b>
        {/* The same words as the card in the inbox and on the phone. */}
        <span className="whitespace-pre-line">{run.text}</span>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="a-btn" disabled={busy} onClick={() => onAnswer(run.card, true)}>
            {t('lockbox_sign_in_yes')}
          </button>
          <button type="button" className="a-btn secondary" disabled={busy} onClick={() => onAnswer(run.card, false)}>
            {t('lockbox_sign_in_no')}
          </button>
        </div>
      </div>
    )
  }
  if (run.state === 'choose') {
    return (
      <div className="a-card" role="status" data-testid="lockbox-sign-in">
        <b>{t('lockbox_sign_in_choose')}</b>
        <div className="flex flex-wrap gap-2">
          {run.choices.map((c) => (
            <button key={`${c.computer} ${c.profile}`} type="button" className="a-btn secondary" disabled={busy} onClick={() => onChoose(c)}>
              {t('lockbox_sign_in_browser', { label: c.label, computer: c.computer })}
            </button>
          ))}
        </div>
        {close}
      </div>
    )
  }
  const said =
    run.state === 'done' || run.state === 'failed'
      ? run.message
      : t(run.state === 'declined' ? 'lockbox_sign_in_declined' : 'lockbox_sign_in_expired')
  return (
    <div className="a-card" role="status" data-testid="lockbox-sign-in">
      <span className={run.state === 'done' ? undefined : 'a-warn-t'}>{said}</span>
      {close}
    </div>
  )
}
