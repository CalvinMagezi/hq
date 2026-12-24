import { Check } from 'lucide-react'
import { t } from '~/strings'
import type { QuickState } from '~/lib/quickReplies'

/**
 * What a reply offers, as buttons under it. A tap sends exactly that text. "Something else" opens the
 * composer on the same card. A question shows what was answered; a list of steps ticks off the ones
 * already tapped and keeps the rest; a guess at what comes next is only buttons, as the box is right there.
 */
export function QuickReplies({ state, onPick, onOther }: { state: NonNullable<QuickState>; onPick: (text: string) => void; onOther: () => void }) {
  if (state.kind === 'answered') {
    return (
      <p className="a-cap a-muted hq-quick-done">
        <Check className="a-ic xs a-ok-t" aria-hidden="true" /> {t('chat_quick_answered', { text: state.text })}
      </p>
    )
  }
  const done = state.done ?? []
  return (
    <div className="hq-quick" role="group" aria-label={t('chat_quick_label')}>
      {done.map((text) => (
        <span key={text} className="a-cap a-muted hq-quick-sent" aria-label={t('chat_quick_sent', { text })}>
          <Check className="a-ic xs a-ok-t" aria-hidden="true" /> {text}
        </span>
      ))}
      {state.options.map((text) => (
        <button key={text} type="button" className="a-btn secondary compact" onClick={() => onPick(text)}>
          {text}
        </button>
      ))}
      {!state.next && state.options.length > 0 && (
        <button type="button" className="a-btn quiet compact" onClick={onOther}>
          {t('chat_quick_other')}
        </button>
      )}
    </div>
  )
}
