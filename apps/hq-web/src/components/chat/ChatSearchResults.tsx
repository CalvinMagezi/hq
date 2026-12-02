import { useEffect, useState } from 'react'
import { Loader2 } from 'lucide-react'
import { t, tn } from '~/strings'
import { relTime } from '~/lib/time'
import { MIN_SEARCH_CHARS, searchThreads, type SearchFrom, type SearchHas, type SearchPeriod, type SnippetPart, type ThreadSearchResult } from '~/lib/threadSearchApi'
import { MessageWindowSheet } from './MessageWindowSheet'
import { lockNow, unlockToken } from '~/lib/appLock'
import './chat.css'

/** Wait for a pause in typing before asking the server. */
const DEBOUNCE_MS = 250

interface Props {
  query: string
  onOpenChat: (threadId: string) => void
}

/** `busy` keeps the last answer on screen, dimmed, while the next one is fetched: a list that blanks on every pause flickers. */
type State = { kind: 'working' } | { kind: 'failed' } | { kind: 'done'; result: ThreadSearchResult; busy?: boolean }

/** What was said, found by the words in it: summaries ("Matters") first, then the messages, each opening at its place. */
export function ChatSearchResults({ query, onOpenChat }: Props) {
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
      searchThreads(text, { from, has, period })
        .then((result) => {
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
  }, [text, from, has, period])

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
      {state.kind === 'done' && state.result.matters.length === 0 && state.result.messages.length === 0 && (
        <p className="a-body-sm a-muted hq-chat-empty">{t('chat_search_none', { query: text })}</p>
      )}
      {state.kind === 'done' && state.result.privateHidden && !unlockToken() && (
        <p className="a-cap a-muted hq-chat-empty">{t('chat_search_private_off')}</p>
      )}
      {state.kind === 'done' && state.result.partial && state.result.messages.length > 0 && (
        <p className="a-cap a-muted hq-chat-empty">{t('chat_search_partial')}</p>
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
            <button key={m.messageId} type="button" className="a-row hq-find-row" onClick={() => setOpen({ threadId: m.threadId, messageId: m.messageId, title: m.threadTitle })}>
              <span className="a-row-main">
                <b>{m.threadTitle || t('chat_new_chat')}</b>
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
