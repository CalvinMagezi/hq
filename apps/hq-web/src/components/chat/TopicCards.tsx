import { useState } from 'react'
import { GitBranch } from 'lucide-react'
import { t, type StringKey } from '~/strings'
import { HqHttpError } from '~/lib/hqAuth'
import type { TopicCard } from '~/lib/topicCards'
import { topicCardNow, type TopicNow } from '~/lib/topicSections'
import { topicsApi, type TopicRef } from '~/lib/topicsApi'
import { useTopicList } from '../topics/useTopicList'
import { useTopicsUi } from './TopicsContext'

const HTTP_CONFLICT = 409

/** Under a reply in the main chat: the topics it passed work to, and the ones it offers to. Nothing is drawn when topics are off. */
export function TopicCards({ messageId, cards }: { messageId: string; cards: (TopicCard | null)[] }) {
  const ui = useTopicsUi()
  if (!ui.enabled) return null
  return cards.map((card, index) => {
    if (!card) return null
    return <SavedCard key={index} messageId={messageId} index={index} saved={card} onOpen={ui.openTopic} />
  })
}

type Tapped = Pick<TopicCard, 'answer' | 'topic'>

/** The card as the owner's tap leaves it, until the saved reply comes back with the same answer in it. */
function SavedCard({ messageId, index, saved, onOpen }: { messageId: string; index: number; saved: TopicCard; onOpen: (topic: TopicRef) => void }) {
  const [tapped, setTapped] = useState<Tapped | null>(null)
  const [busy, setBusy] = useState(false)
  const [said, setSaid] = useState<StringKey | null>(null)
  const { topics } = useTopicList(true)
  const card = saved.answer || !tapped ? saved : { ...saved, ...tapped }

  const answer = async (take: boolean) => {
    if (busy) return
    setBusy(true)
    setSaid(null)
    try {
      const topic = (await topicsApi.answerCard(messageId, index, take)) ?? saved.topic
      setTapped({ answer: take ? 'taken' : 'declined', topic })
      if (take && topic) onOpen(topic)
    } catch (err) {
      const elsewhere = err instanceof HqHttpError && err.status === HTTP_CONFLICT && err.message === 'answered_already'
      setSaid(elsewhere ? 'topic_card_done_elsewhere' : 'topic_card_failed')
    } finally {
      setBusy(false)
    }
  }
  const now = topicCardNow(topics?.find((x) => x.id === card.topic?.id))
  return <TopicCardView card={card} now={now} busy={busy} said={said} onOpen={onOpen} onAnswer={(take) => void answer(take)} />
}

const NOW: Record<TopicNow, StringKey> = { needs: 'topic_card_needs_you', working: 'topic_card_working', unread: 'topic_card_answered' }

interface ViewProps {
  card: TopicCard
  now: TopicNow | null
  busy: boolean
  said: StringKey | null
  onOpen: (topic: TopicRef) => void
  onAnswer: (take: boolean) => void
}

/** Work passed to a topic, with what goes on there and the way in; or an offer to, with the exact words a tap sends. */
export function TopicCardView({ card, now, busy, said, onOpen, onAnswer }: ViewProps) {
  // Turned down: it leaves the reply as if it had not been offered.
  if (card.answer === 'declined') return null
  const waits = card.offer && !card.answer
  const title = waits ? t(card.topic ? 'topic_card_offer' : 'topic_card_offer_new', { name: card.name }) : t('topic_card_sent', { name: card.name })
  return (
    <div className="a-card hq-tcard" role="group" aria-label={title}>
      <p className="a-body-sm-b hq-tcard-title">
        <GitBranch className="a-ic sm" aria-hidden="true" /> {title}
      </p>
      {card.prompt && <p className="a-body-sm a-muted hq-tcard-words">{card.prompt}</p>}
      {!waits && now && <p className={`a-body-sm${now === 'needs' ? ' a-warn-t' : ''}`}>{t(NOW[now])}</p>}
      {said && (
        <p className="a-body-sm" role="status">
          {t(said)}
        </p>
      )}
      {waits ? (
        <div className="hq-tcard-acts">
          <button type="button" className="a-btn secondary compact" disabled={busy} onClick={() => onAnswer(true)}>
            {t('topic_card_send')}
          </button>
          <button type="button" className="a-btn quiet compact" disabled={busy} onClick={() => onAnswer(false)}>
            {t('topic_card_not_now')}
          </button>
        </div>
      ) : (
        card.topic && <OpenButton topic={card.topic} onOpen={onOpen} />
      )}
    </div>
  )
}

function OpenButton({ topic, onOpen }: { topic: TopicRef; onOpen: (topic: TopicRef) => void }) {
  return (
    <div className="hq-tcard-acts">
      <button type="button" className="a-btn secondary compact" onClick={() => onOpen(topic)}>
        {t('topic_card_open', { name: topic.name })}
      </button>
    </div>
  )
}

/** "Open Website" under a line that reports on a topic. */
export function OpenTopicButton({ topic }: { topic: TopicRef }) {
  const ui = useTopicsUi()
  return ui.enabled ? <OpenButton topic={topic} onOpen={ui.openTopic} /> : null
}
