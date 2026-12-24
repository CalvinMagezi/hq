import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { t, tn } from '~/strings'
import type { Topic } from '~/lib/topicsApi'
import { isNewTopic, matchingTopics, topicNeedsOwner, topicRunning, topicSections } from '~/lib/topicSections'
import { standsLine } from '~/lib/topicStands'
import { shortDay } from '~/lib/time'

interface Props {
  /** Every topic; undefined until HQ has answered. */
  topics: Topic[] | undefined
  chats: Topic[]
  failed: boolean
  onRetry: () => void
  /** The topic open beside the list. */
  current?: string
}

/** Every topic in one list: what waits on the owner, what HQ is working on, the recent ones, and settled ones folded away. */
export function TopicList({ topics, chats, failed, onRetry, current }: Props) {
  const [query, setQuery] = useState('')
  const searching = query.trim() !== ''
  const s = topicSections(matchingTopics(topics ?? [], query), chats)
  const none = !s.needs.length && !s.working.length && !s.recent.length && !s.settled.length
  const row = (topic: Topic) => <TopicRow key={topic.id} topic={topic} current={topic.id === current} />
  const group = (title: string, list: Topic[]) =>
    list.length > 0 && (
      <section aria-label={title}>
        <h2 className="a-grp">{title}</h2>
        {list.map(row)}
      </section>
    )

  if (!topics) {
    return failed ? (
      <div className="hq-topics-list" role="alert">
        <p className="a-body-sm">{t('topic_list_failed')}</p>
        <button type="button" className="a-btn secondary compact" onClick={onRetry}>
          {t('topic_retry')}
        </button>
      </div>
    ) : (
      <p className="hq-topics-list a-body-sm a-muted" role="status">
        <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('topic_list_loading')}
      </p>
    )
  }
  if (topics.length === 0) {
    return <p className="hq-topics-list a-body-sm a-muted">{t('topic_list_empty')}</p>
  }
  return (
    <div className="hq-topics-list">
      <input className="a-input" type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t('topic_list_search')} aria-label={t('topic_list_search')} />
      {!searching && <p className="a-body-sm a-muted">{t('topic_list_about')}</p>}
      {none && <p className="a-body-sm a-muted">{t('topic_list_none')}</p>}
      {group(t('topic_needs_you'), s.needs)}
      {group(t('topic_list_working'), s.working)}
      {group(t('topic_list_recent'), s.recent)}
      {/* A search shows what it found: settled topics are not hidden from it. */}
      {searching
        ? group(t('topic_list_settled'), s.settled)
        : s.settled.length > 0 && (
            <details>
              <summary className="a-grp">
                {t('topic_list_settled')}
                <em className="a-count">{s.settled.length}</em>
              </summary>
              {s.settled.map(row)}
            </details>
          )}
    </div>
  )
}

function TopicRow({ topic, current }: { topic: Topic; current: boolean }) {
  const navigate = useNavigate()
  const messages = tn('topic_messages', topic.messageCount)
  const stands = standsLine(topic.line)
  const needs = topicNeedsOwner(topic)
  const facts =
    topic.state === 'settled'
      ? t('topic_search_settled', { date: shortDay(topic.settledAt ?? topic.lastActivityAt), messages })
      : t('topic_search_active', { date: shortDay(topic.lastActivityAt), messages })
  return (
    <button type="button" className="a-row hq-topics-row" aria-current={current ? 'page' : undefined} onClick={() => void navigate({ to: '/topics/$id', params: { id: topic.id } })}>
      <span className="a-row-main">
        <b>
          {/* The heading over the row says it too, so the marks are for the eye only. */}
          {needs && <span className="a-warn-t" aria-hidden="true">! </span>}
          {!needs && topicRunning(topic) && <span className="hq-topics-dot" aria-hidden="true" />}
          {topic.name}
          {isNewTopic(topic, Date.now()) && <span className="hq-topics-new">{t('topic_list_new')}</span>}
        </b>
        {stands && <span className="hq-topics-stands">{stands}</span>}
        <span>{t('topic_search_hit', { tag: topic.tag, date: facts })}</span>
      </span>
    </button>
  )
}
