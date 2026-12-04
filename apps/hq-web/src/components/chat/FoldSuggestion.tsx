import { useState } from 'react'
import { t, tn } from '~/strings'
import { runAction, foldedLine, firstName } from '~/lib/topicActions'
import { decline, declined } from '~/lib/topicSuggest'
import { topicsApi } from '~/lib/topicsApi'

/** What HQ proposes: the messages that read as one subject, and the name it would give them. */
export interface FoldOffer {
  name: string
  messageIds: string[]
}

interface Props {
  offer: FoldOffer
  /** After a fold went through: refetch what is drawn. */
  onDone: () => void
}

/** "New subject. Fold “X” (12 messages) into a topic?" (T-Phone-Suggest): Fold, or Not now, which is remembered for this subject. */
export function FoldSuggestion({ offer, onDone }: Props) {
  const [gone, setGone] = useState(() => declined(offer.name))
  const [busy, setBusy] = useState(false)
  if (gone) return null
  const fold = async () => {
    if (busy) return
    setBusy(true)
    const out = await runAction(() => topicsApi.fold(offer.messageIds, { new: { name: offer.name } }), (r) => foldedLine(offer.messageIds.length, firstName(r, offer.name)))
    setBusy(false)
    if (out.ok) {
      setGone(true)
      onDone()
    }
  }
  return (
    <div className="hq-offer hq-suggest" role="group" aria-label={t('topic_suggest_lead')}>
      <span className="a-body-sm a-muted">
        <b>{t('topic_suggest_lead')}</b> {t('topic_suggest_ask', { name: offer.name, messages: tn('topic_messages', offer.messageIds.length) })}
      </span>
      <span className="a-btns">
        <button type="button" className="a-btn secondary compact" disabled={busy} onClick={() => void fold()}>
          {t('topic_suggest_fold')}
        </button>
        <button
          type="button"
          className="a-btn quiet compact"
          onClick={() => {
            decline(offer.name)
            setGone(true)
          }}
        >
          {t('topic_suggest_not_now')}
        </button>
      </span>
    </div>
  )
}
