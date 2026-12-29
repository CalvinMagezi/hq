import { useCallback, useMemo } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { t } from '~/strings'
import { useWS } from '~/context/WebSocketContext'
import { useSharedConnection } from '~/lib/connection'
import { errorCode, topicsApi, type TopicRef } from '~/lib/topicsApi'
import { Panes } from '../ui/Panes'
import { TopicPane } from '../chat/TopicPane'
import { TopicsUiContext, type OpenTopicOptions, type TopicsUi } from '../chat/TopicsContext'
import { useChatOutbox } from '../chat/useChatOutbox'
import { useTopicsConfig } from '../chat/useTopicsFeed'
import { useThreadSessions } from '../chat/useThreadSessions'
import { TopicList } from './TopicList'
import { useTopicList } from './useTopicList'

interface Props {
  /** The topic open beside the list, from the address. */
  id?: string
  /** A message of it to open at. */
  at?: string
}

/**
 * The Topics place: every topic in a list, with what HQ is working on at the top, and the open one beside it with where it
 * stands, everything said about it and its own chat. On a narrow screen the open topic takes the list's place.
 */
export function TopicsPage({ id, at }: Props) {
  const navigate = useNavigate()
  const { config, on, failed: configFailed, retry: retryConfig } = useTopicsConfig(true)
  const { topics, failed, retry } = useTopicList(on)
  // A topic past the end of the list, or one an old link names by a tag it no longer has.
  const listed = topics?.find((x) => x.id === id)
  const asked = useQuery({ queryKey: ['topic-ref', id], queryFn: () => topicsApi.detail(id ?? ''), enabled: on && !!id && (!!topics || failed) && !listed, retry: false })
  const ref: TopicRef | undefined = listed ?? asked.data?.topic

  const gone = errorCode(asked.error) === 'unknown_topic'

  const missing = gone ? 'topic_gone' : 'topic_failed'
  const words = !id ? 'topic_list_pick' : asked.isError || configFailed ? missing : 'topic_loading'

  const openTopic = useCallback(
    (topic: TopicRef, options: OpenTopicOptions = {}) => void navigate({ to: '/topics/$id', params: { id: topic.id }, search: options.messageId ? { at: options.messageId } : {} }),
    [navigate],
  )
  const ui: TopicsUi = useMemo(() => ({ enabled: on, openTopic }), [on, openTopic])
  const close = () => void navigate({ to: '/topics' })

  if (config && !config.enabled) {
    return (
      <div className="hq-topics-off">
        <p className="a-body">{t('topic_err_topics_off')}</p>
        <Link to="/settings/chat" className="a-btn compact">
          {t('topic_list_open_settings')}
        </Link>
      </div>
    )
  }
  return (
    <TopicsUiContext.Provider value={ui}>
      <Panes
        // HQ not saying whether topics are on is the same to the reader as the list not coming.
        list={<TopicList topics={topics} failed={failed || configFailed} onRetry={configFailed ? retryConfig : retry} current={id} />}
        listLabel={t('place_topics')}
        detail={
          ref ? (
            <OpenTopic key={ref.id} topic={ref} at={at} onClose={close} onOpen={openTopic} />
          ) : (
            <div className="hq-topics-pick">
              <p className="a-body-sm a-muted" role={id && (asked.isError || configFailed) ? 'alert' : undefined}>
                {t(words)}
              </p>
              {id && (
                <button type="button" className="a-btn secondary compact" onClick={close}>
                  {t('topic_chat_back')}
                </button>
              )}
            </div>
          )
        }
        detailLabel={ref?.name ?? t('place_topics')}
        showDetail={!!id}
        className="hq-topics-panes"
        resizeKey="topics"
      />
    </TopicsUiContext.Provider>
  )
}

/** The open topic, with what its chat needs from the connection. */
function OpenTopic({ topic, at, onClose, onOpen }: { topic: TopicRef; at?: string; onClose: () => void; onOpen: (topic: TopicRef) => void }) {
  const { send, connected } = useWS()
  const connState = useSharedConnection()
  const outbox = useChatOutbox(null)
  const watched = useThreadSessions(null, false, false)
  const opened = useMemo(() => ({ topic, messageId: at }), [topic.id, topic.name, topic.tag, at])
  return <TopicPane opened={opened} sessions={watched.sessions} connected={connected} connState={connState} send={send} outbox={outbox} latestSaved="" backTo="topics" onClose={onClose} onOpen={onOpen} />
}
