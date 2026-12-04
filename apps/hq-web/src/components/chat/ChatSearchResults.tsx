import { useEffect, useState } from 'react'
import { Loader2 } from 'lucide-react'
import { t, tn } from '~/strings'
import { relTime } from '~/lib/time'
import { MIN_SEARCH_CHARS, searchThreads, type SearchFrom, type SearchHas, type SearchPeriod, type SnippetPart, type ThreadSearchResult } from '~/lib/threadSearchApi'
import { MessageWindowSheet } from './MessageWindowSheet'
import { useTopicsUi } from './TopicsContext'
import { runAction } from '~/lib/topicActions'
import { topicsApi, type Topic, type TopicRef } from '~/lib/topicsApi'
import { shortDate, shortDateTime } from '~/lib/topicWords'
import { lockNow, unlockToken } from '~/lib/appLock'
import './chat.css'

/** Wait for a pause in typing before asking the server. */
const DEBOUNCE_MS = 250

interface Props {
  query: string
  onOpenChat: (threadId: string) => void
  /** "Show in chat" on a topic: it opens beside the chat and the search closes. */
  onShowTopic?: (topic: TopicRef, messageId?: string) => void
}

/** `busy` keeps the last answer on screen, dimmed, while the next one is fetched: a list that blanks on every pause flickers. */
type State = { kind: 'working' } | { kind: 'failed' } | { kind: 'done'; result: ThreadSearchResult; busy?: boolean }

/** What was said, found by the words in it: summaries ("Matters") first, then the messages, each opening at its place. */
export function ChatSearchResults({ query, onOpenChat, onShowTopic }: Props) {
  const topicsOn = useTopicsUi().enabled
  // One topic's messages only, picked from the #tag chips; the chips come from the last search with no topic picked.
  const [topic, setTopic] = useState<string | undefined>(undefined)
  const [tags, setTags] = useState<Topic[]>([])
  // Bumped when a topic is brought back, so the answer is asked for again.
  const [again, setAgain] = useState(0)
  const [from, setFrom] = useState<SearchFrom | undefined>(undefined)
  const [has, setHas] = useState<SearchHas | undefined>(undefined)
  const [period, setPeriod] = useState<SearchPeriod>('any')
  const [state, setState] = useState<State>({ kind: 'working' })
  const [open, setOpen] = useState<{ threadId: string; messageId: string; title: string } | null>(null)
  const text = query.trim()

  useEffect(() => {
    setState((prev) => (prev.kind === 'done' ? { ...prev, busy: true } : { kind: 'working' }))
    let live = true
    const timer = setTimeout(() => {
      searchThreads(text, { from, has, period, topic: topicsOn ? topic : undefined })
        .then((result) => {
          if (!topic) setTags(result.topics.slice(0, 8))
          // Private chats were left out though this app holds an unlock: the server ended it, so lock.
          if (result.privateHidden && unlockToken()) lockNow()
          if (live) setState({ kind: 'done', result })
        })
        .catch(() => live && setState({ kind: 'failed' }))
    }, DEBOUNCE_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [text, from, has, period, topic, topicsOn, again])

  const filters: { key: SearchFrom | undefined; label: string }[] = [
    { key: undefined, label: t('chat_search_from_any') },
    { key: 'user', label: t('chat_search_from_me') },
    { key: 'assistant', label: t('chat_search_from_hq') },
  ]

  const kinds: { key: SearchHas; label: string }[] = [
    { key: 'files', label: t('chat_search_has_files') },
    { key: 'links', label: t('chat_search_has_links') },
  ]
  const periods: { key: SearchPeriod; label: string }[] = [
    { key: 'any', label: t('chat_search_any_time') },
    { key: 'day', label: t('chat_search_past_day') },
    { key: 'week', label: t('chat_search_past_week') },
    { key: 'month', label: t('chat_search_past_month') },
  ]

  return (
    <div className="hq-find-results" aria-busy={state.kind === 'done' && state.busy === true} style={state.kind === 'done' && state.busy ? { opacity: 0.6 } : undefined}>
      {topicsOn && tags.length > 0 && (
        <div className="hq-find-filters" role="group" aria-label={t('topic_search_topics')}>
          <button type="button" className={`a-chip${topic === undefined ? ' on' : ''}`} aria-pressed={topic === undefined} onClick={() => setTopic(undefined)}>
            {t('topic_search_all')}
          </button>
          {tags.map((x) => (
            <button key={x.id} type="button" className={`a-chip${topic === x.id ? ' on' : ''}`} aria-pressed={topic === x.id} onClick={() => setTopic(topic === x.id ? undefined : x.id)}>
              #{x.tag}
            </button>
          ))}
        </div>
      )}
      <div className="hq-find-filters" role="group" aria-label={t('chat_search_chats')}>
        {filters.map((f) => (
          <button key={f.label} type="button" className={`a-chip${f.key === from ? ' on' : ''}`} aria-pressed={f.key === from} onClick={() => setFrom(f.key)}>
            {f.label}
          </button>
        ))}
        {kinds.map((k) => (
          <button key={k.key} type="button" className={`a-chip${k.key === has ? ' on' : ''}`} aria-pressed={k.key === has} onClick={() => setHas(k.key === has ? undefined : k.key)}>
            {k.label}
          </button>
        ))}
        <label className="a-sr" htmlFor="hq-find-period">
          {t('chat_search_period')}
        </label>
        <select id="hq-find-period" className="a-chip" value={period} onChange={(e) => setPeriod(e.target.value as SearchPeriod)}>
          {periods.map((p) => (
            <option key={p.key} value={p.key}>
              {p.label}
            </option>
          ))}
        </select>
      </div>
      {state.kind === 'working' && (
        <p className="a-body-sm a-muted hq-chat-empty" role="status">
          <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('chat_search_working')}
        </p>
      )}
      {state.kind === 'failed' && (
        <p className="a-body-sm a-muted hq-chat-empty" role="alert">
          {t('chat_search_failed')}
        </p>
      )}
      {state.kind === 'done' && state.result.matters.length === 0 && state.result.messages.length === 0 && !(topicsOn && state.result.topics.length > 0) && (
        <p className="a-body-sm a-muted hq-chat-empty">{t('chat_search_none', { query: text })}</p>
      )}
      {state.kind === 'done' && state.result.privateHidden && !unlockToken() && (
        <p className="a-cap a-muted hq-chat-empty">{t('chat_search_private_off')}</p>
      )}
      {state.kind === 'done' && state.result.partial && state.result.messages.length > 0 && (
        <p className="a-cap a-muted hq-chat-empty">{t('chat_search_partial')}</p>
      )}
      {state.kind === 'done' && topicsOn && state.result.topics.length > 0 && (
        <section>
          <p className="a-grp">{t('topic_search_topics')}</p>
          {state.result.topics.map((x) => (
            <TopicHit key={x.id} topic={x} onShow={() => onShowTopic?.(x)} onBroughtBack={() => setAgain((n) => n + 1)} />
          ))}
        </section>
      )}
      {state.kind === 'done' && state.result.matters.length > 0 && (
        <section>
          <p className="a-grp">{t('chat_search_matters')}</p>
          {state.result.matters.map((m) => (
            <button key={m.ref} type="button" className="a-row hq-find-row" onClick={() => onOpenChat(m.threadId)}>
              <span className="a-row-main">
                <b>{m.threadTitle || t('chat_new_chat')}</b>
                <Marked parts={m.snippet} />
                <span className="a-cap a-muted">{tn('chat_search_matter_size', m.messageCount)}</span>
              </span>
            </button>
          ))}
        </section>
      )}
      {state.kind === 'done' && state.result.messages.length > 0 && (
        <section>
          <p className="a-grp">{t('chat_search_messages')}</p>
          {state.result.messages.map((m) => (
            <button key={m.messageId} type="button" className="a-row hq-find-row" onClick={() => (topicsOn && m.topic && onShowTopic ? onShowTopic(m.topic, m.messageId) : setOpen({ threadId: m.threadId, messageId: m.messageId, title: m.threadTitle }))}>
              <span className="a-row-main">
                <b>{topicsOn && m.topic ? t('topic_search_hit', { tag: m.topic.tag, date: shortDateTime(m.createdAt) }) : m.threadTitle || t('chat_new_chat')}</b>
                {m.role === 'user' && <span className="a-cap a-muted">{t('chat_search_you')}</span>}
                <Marked parts={m.snippet} />
              </span>
              <span className="a-row-trail">{relTime(m.createdAt)}</span>
            </button>
          ))}
        </section>
      )}
      {open && <MessageWindowSheet {...open} onClose={() => setOpen(null)} onOpenChat={onOpenChat} />}
    </div>
  )
}

/** A topic that matches: where it stands, and the two things to do with it. Bring back is for one that settled. */
export function TopicHit({ topic, onShow, onBroughtBack }: { topic: Topic; onShow: () => void; onBroughtBack: () => void }) {
  const [busy, setBusy] = useState(false)
  const messages = tn('topic_messages', topic.messageCount)
  const line = topic.state === 'settled' ? t('topic_search_settled', { date: shortDate(topic.settledAt ?? topic.lastActivityAt), messages }) : t('topic_search_active', { date: shortDate(topic.lastActivityAt), messages })
  const bring = async () => {
    if (busy) return
    setBusy(true)
    const out = await runAction(() => topicsApi.bringBack(topic.id), () => t('topic_done_bring_back', { name: topic.name }))
    setBusy(false)
    if (out.ok) onBroughtBack()
  }
  return (
    <div className="hq-find-topic">
      <span className="a-row-main">
        <b>{topic.name}</b>
        <span className="a-cap a-muted">{line}</span>
      </span>
      <span className="a-btns">
        {topic.state === 'settled' && (
          <button type="button" className="a-btn secondary compact" disabled={busy} onClick={() => void bring()}>
            {t('topic_search_bring_back')}
          </button>
        )}
        <button type="button" className="a-btn quiet compact" onClick={onShow}>
          {t('topic_search_show')}
        </button>
      </span>
    </div>
  )
}

function Marked({ parts }: { parts: SnippetPart[] }) {
  return (
    <span className="hq-find-text">
      {parts.map((part, i) => (
        <Part key={i} part={part} />
      ))}
    </span>
  )
}

function Part({ part }: { part: SnippetPart }) {
  const Tag = part.match ? 'mark' : 'span'
  return <Tag>{part.text}</Tag>
}

export const searchIsLive = (query: string) => query.trim().length >= MIN_SEARCH_CHARS
