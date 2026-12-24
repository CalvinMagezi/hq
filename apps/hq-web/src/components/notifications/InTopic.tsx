import { Link } from '@tanstack/react-router'
import type { TopicRef } from '~/lib/topicRef'
import { t } from '~/strings'

/** Which topic a request was raised in, as the way there. Nothing for one from the main chat. */
export function InTopic({ topic }: { topic?: TopicRef }) {
  if (!topic) return null
  return (
    <Link to="/topics/$id" params={{ id: topic.id }} search={{}} className="a-cap hq-in-topic">
      {t('topic_card_in', { name: topic.name })}
    </Link>
  )
}
