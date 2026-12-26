import { useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { Loader2 } from 'lucide-react'
import { t, tn } from '~/strings'
import type { Topic } from '~/lib/topicsApi'
import { isNewTopic, matchingTopics, topicNeedsOwner, topicRunning, topicSections } from '~/lib/topicSections'
import { standsLine } from '~/lib/topicStands'
import { openWorkLine } from '~/lib/topicOpenWork'
import type { MessageHit } from '~/lib/threadSearchApi'
import { dayAndTime, shortDay } from '~/lib/time'
import { Marked } from '../chat/Marked'
import { useSaidInTopics } from './useSaidInTopics'

interface Props {
  /** Every topic; undefined until HQ has answered. */
  topics: Topic[] | undefined
  failed: boolean
  onRetry: () => void
  /** The topic open beside the list. */
  current?: string
}

/**
 * Every topic in one list: what waits on the owner, new answers, what HQ is working on, the recent ones, and settled ones
 * folded away. The field on top finds a topic by its name at once, then by any words said in it.
 */
export function TopicList({ topics, failed, onRetry, current }: Props) {
  const [query, setQuery] = useState('')
  const searching = query.trim() !== ''
  const navigate = useNavigate()
  const said = useSaidInTopics(query)
  // The open topic is in front of the owner: its answer is not new, whatever the last read said.
  const seen = (topics ?? []).map((x) => (x.id === current && x.chat ? { ...x, chat: { ...x.chat, unread: false } } : x))
  const s = topicSections(matchingTopics(seen, query))
  const named = [...s.needs, ...s.unread, ...s.working, ...s.recent, ...s.settled]
  const none = named.length === 0 && said.hits.length === 0 && !said.working
  const openFirst = () => {
    const hit = said.hits[0]
    if (named.length > 0) void navigate({ to: '/topics/$id', params: { id: named[0].id } })
    else if (hit?.topic) void navigate({ to: '/topics/$id', params: { id: hit.topic.id }, search: { at: hit.messageId } })
  }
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
      <input
        className="a-input"
        type="search"
        enterKeyHint="search"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && searching && !e.nativeEvent.isComposing) openFirst()
        }}
        placeholder={t('topic_list_search')}
        aria-label={t('topic_list_search')}
      />
      {none && <p className="a-body-sm a-muted">{t('topic_list_none')}</p>}
      {group(t('topic_needs_you'), s.needs)}
      {group(t('topic_list_unread'), s.unread)}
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
      {said.hits.length > 0 && (
        <section aria-label={t('topic_list_said')} aria-busy={said.working}>
          <h2 className="a-grp">{t('topic_list_said')}</h2>
          {said.partial && <p className="a-cap a-muted">{t('topic_list_said_partial')}</p>}
          {said.hits.map((hit) => (
            <SaidRow key={hit.messageId} hit={hit} />
          ))}
        </section>
      )}
      {said.asked && said.hits.length === 0 && (said.working || said.failed) && (
        <p className="a-body-sm a-muted" role="status">
          {t(said.failed ? 'topic_list_said_failed' : 'topic_list_said_working')}
        </p>
      )}
    </div>
  )
}

function TopicRow({ topic, current }: { topic: Topic; current: boolean }) {
  const navigate = useNavigate()
  const messages = tn('topic_messages', topic.messageCount)
  // What is open now, from the task list, over what HQ wrote when it last read the topic.
  const stands = topic.openWork ? openWorkLine(topic.openWork) : standsLine(topic.line)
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
        <span>{facts}</span>
      </span>
    </button>
  )
}

/** Words said inside a topic: a tap opens the topic at that message. */
function SaidRow({ hit }: { hit: MessageHit }) {
  const topic = hit.topic
  if (!topic) return null
  return (
    <Link to="/topics/$id" params={{ id: topic.id }} search={{ at: hit.messageId }} className="a-row hq-topics-row hq-find-row">
      <span className="a-row-main">
        <b>{topic.name}</b>
        <Marked parts={hit.snippet} />
        <span>{t(hit.role === 'user' ? 'topic_list_said_you' : 'topic_list_said_hq', { date: dayAndTime(hit.createdAt) })}</span>
      </span>
    </Link>
  )
}
