import { GitBranch } from 'lucide-react'
import { t } from '~/strings'
import type { TopicRef } from '~/lib/topicRef'
import { useTopicsUi } from './TopicsContext'

/**
 * Under a reply that drew on other topics: "From <topic>" opens that topic at the source, and with one source a second chip
 * offers "Continue there". The answer stays where it was asked. Nothing is drawn when topics are off.
 */
export function FromChips({ topics, sourceMessageId }: { topics: TopicRef[]; sourceMessageId?: string }) {
  const ui = useTopicsUi()
  if (!ui.enabled || topics.length === 0) return null
  return (
    <div className="hq-from-row">
      {topics.map((topic) => (
        <button
          key={topic.id}
          type="button"
          className="hq-from"
          aria-label={t('topic_from_label', { name: topic.name })}
          onClick={() => ui.openTopic(topic, { messageId: sourceMessageId })}
        >
          <GitBranch className="a-ic xs" aria-hidden="true" />
          {t('topic_from_chip', { name: topic.name })}
        </button>
      ))}
      {topics.length === 1 && (
        <button type="button" className="a-chip" onClick={() => ui.openTopic(topics[0], { focus: true })}>
          {t('topic_continue_there')}
        </button>
      )}
    </div>
  )
}
