import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ArrowLeft, Loader2, X } from 'lucide-react'
import { t, tn } from '~/strings'
import { topicsApi, type Topic, type TopicRef } from '~/lib/topicsApi'
import { topicNeedsOwner, topicRunning, topicSections } from '~/lib/topicStrip'
import { shortDate } from '~/lib/topicWords'

interface Props {
  chats: Topic[]
  onOpen: (topic: TopicRef) => void
  onClose: () => void
}

/** Every topic in one list beside the chat: running and waiting ones first, settled ones folded away. */
export function TopicList({ chats, onOpen, onClose }: Props) {
  const [q, setQ] = useState('')
  const query = q.trim()
  const list = useQuery({ queryKey: ['topic-list', query], queryFn: () => topicsApi.list({ state: 'all', q: query || undefined, limit: 100 }), retry: false })
  const sections = topicSections(list.data ?? [], chats)

  const row = (topic: Topic) => {
    const messages = tn('topic_messages', topic.messageCount)
    const needs = topicNeedsOwner(topic)
    return (
      <button key={topic.id} type="button" className="a-row" onClick={() => onOpen({ id: topic.id, tag: topic.tag, name: topic.name })}>
        <span className="a-row-main">
          <b>{topic.name}</b>
          <span>
            #{topic.tag} ·{' '}
            {topic.state === 'settled'
              ? t('topic_search_settled', { date: shortDate(topic.settledAt ?? topic.lastActivityAt), messages })
              : t('topic_search_active', { date: shortDate(topic.lastActivityAt), messages })}
          </span>
        </span>
        {(needs || topicRunning(topic)) && (
          <span className="a-row-trail">{needs ? <b className="a-warn-t">{t('topic_needs_you')}</b> : t('topic_running')}</span>
        )}
      </button>
    )
  }

  return (
    <section className="hq-topic" aria-label={t('topic_list_title')}>
      <div className="a-pane-head hq-topic-head">
        <button type="button" className="a-ib sm hq-topic-back" aria-label={t('topic_back_main')} onClick={onClose}>
          <ArrowLeft className="a-ic sm" aria-hidden="true" />
        </button>
        <b className="a-body-sm-b hq-topic-title">{t('topic_list_title')}</b>
        <button type="button" className="a-ib sm" aria-label={t('close')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      <div className="hq-topic-body">
        <input className="a-input" type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('topic_list_search')} aria-label={t('topic_list_search')} />
        {list.isPending && (
          <p className="a-body-sm a-muted" role="status">
            <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('topic_loading')}
          </p>
        )}
        {list.isError && (
          <p className="a-body-sm" role="alert">
            {t('topic_failed')}
          </p>
        )}
        {list.data?.length === 0 && <p className="a-body-sm a-muted">{t('topic_list_empty')}</p>}
        {sections.running.length > 0 && (
          <div>
            <span className="a-grp">{t('topic_running')}</span>
            {sections.running.map(row)}
          </div>
        )}
        {sections.recent.length > 0 && (
          <div>
            <span className="a-grp">{t('topic_list_recent')}</span>
            {sections.recent.map(row)}
          </div>
        )}
        {sections.settled.length > 0 && (
          <details>
            <summary className="a-grp">
              {t('topic_list_settled')}
              <em className="a-count">{sections.settled.length}</em>
            </summary>
            {sections.settled.map(row)}
          </details>
        )}
      </div>
    </section>
  )
}
