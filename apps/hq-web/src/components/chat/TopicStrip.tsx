import { List } from 'lucide-react'
import { t } from '~/strings'
import { stripTopics } from '~/lib/topicStrip'
import type { Topic, TopicRef } from '~/lib/topicsApi'

interface Props {
  chats: Topic[]
  /** The topic on screen; none means the main chat. */
  current?: TopicRef
  onMain: () => void
  onOpen: (topic: TopicRef) => void
  onAll: () => void
}

/**
 * Where am I, and what else is going: one line with the main chat and the topic chats. A dot is a reply running, "!" waits
 * on the owner. Shapes as well as colour, and both are said in the button's name.
 */
export function TopicStrip({ chats, current, onMain, onOpen, onAll }: Props) {
  return (
    <nav className="hq-strip" aria-label={t('topic_strip_label')}>
      <button type="button" className="a-chip" aria-current={current ? undefined : 'page'} onClick={onMain}>
        {t('topic_strip_main')}
      </button>
      {stripTopics(chats, current).map((topic) => (
        <button
          key={topic.id}
          type="button"
          className="a-chip"
          aria-current={current?.id === topic.id ? 'page' : undefined}
          aria-label={topic.needs ? t('topic_strip_needs', { name: topic.name }) : topic.running ? t('topic_strip_running', { name: topic.name }) : topic.name}
          onClick={() => onOpen({ id: topic.id, tag: topic.tag, name: topic.name })}
        >
          #{topic.tag}
          {topic.needs && <b className="a-warn-t" aria-hidden="true">!</b>}
          {!topic.needs && topic.running && <span className="hq-strip-dot" aria-hidden="true" />}
        </button>
      ))}
      <button type="button" className="a-ib sm" aria-label={t('topic_strip_all')} title={t('topic_strip_all')} onClick={onAll}>
        <List className="a-ic sm" aria-hidden="true" />
      </button>
    </nav>
  )
}
