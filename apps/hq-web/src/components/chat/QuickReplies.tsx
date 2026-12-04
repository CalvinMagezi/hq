import { Check } from 'lucide-react'
import { t } from '~/strings'
import type { QuickState } from '~/lib/quickReplies'

/**
 * The answers a question card offers, as buttons under it. A tap sends exactly that text as the reply
 * to this card. "Something else" opens the composer on the same card. Once answered, the card shows
 * what was said instead.
 */
export function QuickReplies({ state, onPick, onOther }: { state: NonNullable<QuickState>; onPick: (text: string) => void; onOther: () => void }) {
  if (state.kind === 'answered') {
    return (
      <p className="a-cap a-muted hq-quick-done">
        <Check className="a-ic xs a-ok-t" aria-hidden="true" /> {t('chat_quick_answered', { text: state.text })}
      </p>
    )
  }
  return (
    <div className="hq-quick" role="group" aria-label={t('chat_quick_label')}>
      {state.options.map((text) => (
        <button key={text} type="button" className="a-btn secondary compact" onClick={() => onPick(text)}>
          {text}
        </button>
      ))}
      <button type="button" className="a-btn quiet compact" onClick={onOther}>
        {t('chat_quick_other')}
      </button>
    </div>
  )
}
