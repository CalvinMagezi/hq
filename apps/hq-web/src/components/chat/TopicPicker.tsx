import { useEffect, useState } from 'react'
import { Loader2 } from 'lucide-react'
import { t, tn } from '~/strings'
import { topicsApi, type Topic } from '~/lib/topicsApi'
import { Sheet } from '../ui/Sheet'

interface Props {
  title: string
  onClose: () => void
  onPick: (topic: Topic) => void
  /** Topics that cannot be the answer (the one being merged away, the one the messages are in). */
  exclude?: string[]
  /** Offers "New topic" with a name field above the list (the Vault, to give a note or folder a subject). */
  onCreate?: (name: string) => void
}

type Load = { status: 'loading' } | { status: 'failed' } | { status: 'ready'; topics: Topic[] }

/** One list of topics to choose from: for "Add to a topic", merge and move. Never a screen of its own. */
export function TopicPicker({ title, onClose, onPick, exclude = [], onCreate }: Props) {
  const [q, setQ] = useState('')
  const [fresh, setFresh] = useState('')
  const [load, setLoad] = useState<Load>({ status: 'loading' })

  useEffect(() => {
    let live = true
    // A short wait while typing, so each key is not a request.
    const timer = setTimeout(() => {
      topicsApi
        .list({ state: 'all', q: q.trim() || undefined })
        .then((topics) => live && setLoad({ status: 'ready', topics }))
        .catch(() => live && setLoad({ status: 'failed' }))
    }, q === '' ? 0 : 200)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [q])

  const shown = load.status === 'ready' ? load.topics.filter((x) => !exclude.includes(x.id)) : []
  return (
    <Sheet title={title} placement="bottom" onClose={onClose}>
      <div className="hq-topic-picker">
        {onCreate && (
          <form
            className="hq-topic-new"
            onSubmit={(e) => {
              e.preventDefault()
              if (fresh.trim()) onCreate(fresh.trim())
            }}
          >
            <input className="a-input" type="text" value={fresh} maxLength={80} placeholder={t('vault_topic_new_placeholder')} aria-label={t('vault_topic_new_label')} onChange={(e) => setFresh(e.target.value)} />
            <button type="submit" className="a-btn compact" disabled={fresh.trim() === ''}>
              {t('vault_topic_new_do')}
            </button>
          </form>
        )}
        <input className="a-input" type="search" value={q} placeholder={t('topic_pick_search')} aria-label={t('topic_pick_search')} onChange={(e) => setQ(e.target.value)} />
        {load.status === 'loading' && (
          <p className="a-body-sm a-muted" role="status">
            <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('topic_pick_loading')}
          </p>
        )}
        {load.status === 'failed' && (
          <p className="a-body-sm" role="alert">
            {t('topic_pick_failed')}
          </p>
        )}
        {load.status === 'ready' && shown.length === 0 && <p className="a-body-sm a-muted">{t('topic_pick_empty')}</p>}
        {shown.map((topic) => (
          <button key={topic.id} type="button" className="a-row" onClick={() => onPick(topic)}>
            <span className="a-row-main">
              <b>{topic.name}</b>
              <span className="a-cap a-muted">
                #{topic.tag} · {tn('topic_messages', topic.messageCount)}
                {topic.state === 'settled' ? ` · ${t('topic_pick_settled')}` : ''}
              </span>
            </span>
          </button>
        ))}
      </div>
    </Sheet>
  )
}
