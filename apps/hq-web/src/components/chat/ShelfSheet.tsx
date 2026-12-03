import { useEffect, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { ExternalLink, FileText, Loader2, Star } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { t } from '~/strings'
import { relTime } from '~/lib/time'
import { formatBytes } from '~/lib/chatUploads'
import { fetchShelf, isWebUrl, linkHost, type ShelfItem, type ShelfTab } from '~/lib/shelfApi'
import './chat.css'

interface Props {
  /** The tab to start on; the Shelf opens on Made by default. */
  initialTab?: ShelfTab
  onClose: () => void
  /** Opens the chat a thing came from. */
  onOpenChat: (threadId: string) => void
}

type State = { kind: 'working' } | { kind: 'failed' } | { kind: 'done'; items: ShelfItem[] }

/**
 * Everything the chats hold that is a thing rather than a sentence: files HQ made, files you shared,
 * and links. It is a view over the messages, so it never disagrees with the chats, and each item
 * names the chat it came from. Files open in the viewers the app already has.
 */
export function ShelfSheet({ initialTab = 'made', onClose, onOpenChat }: Props) {
  const [tab, setTab] = useState<ShelfTab>(initialTab)
  const [state, setState] = useState<State>({ kind: 'working' })

  useEffect(() => {
    let live = true
    setState({ kind: 'working' })
    fetchShelf(tab)
      .then((items) => live && setState({ kind: 'done', items }))
      .catch(() => live && setState({ kind: 'failed' }))
    return () => {
      live = false
    }
  }, [tab])

  const tabs: { key: ShelfTab; label: string }[] = [
    { key: 'made', label: t('shelf_made') },
    { key: 'shared', label: t('shelf_shared') },
    { key: 'links', label: t('shelf_links') },
    { key: 'saved', label: t('shelf_saved') },
  ]
  const empty = {
    made: t('shelf_empty_made'),
    shared: t('shelf_empty_shared'),
    links: t('shelf_empty_links'),
    saved: t('shelf_empty_saved'),
  }[tab]

  return (
    <Sheet title={t('shelf_title')} onClose={onClose} placement="side">
      <div className="hq-find-filters" role="group" aria-label={t('shelf_title')}>
        {tabs.map((x) => (
          <button key={x.key} type="button" className={`a-chip${x.key === tab ? ' on' : ''}`} aria-pressed={x.key === tab} onClick={() => setTab(x.key)}>
            {x.label}
          </button>
        ))}
      </div>
      {state.kind === 'working' && <Loader2 className="a-ic animate-spin" aria-label={t('shelf_loading')} />}
      {state.kind === 'failed' && (
        <p className="a-body-sm a-muted" role="alert">
          {t('shelf_failed')}
        </p>
      )}
      {state.kind === 'done' && state.items.length === 0 && <p className="a-body-sm a-muted">{empty}</p>}
      {state.kind === 'done' && state.items.length > 0 && (
        <ul className="hq-shelf-list">
          {state.items.map((item) => (
            <li key={`${item.messageId}:${item.path ?? item.name}`} className="hq-shelf-item">
              <ShelfRow item={item} onOpenFile={onClose} onOpenChat={() => onOpenChat(item.threadId)} />
              <button type="button" className="a-link hq-shelf-from" onClick={() => onOpenChat(item.threadId)}>
                {t('shelf_from_chat', { title: item.threadTitle || t('chat_new_chat') })} · {relTime(item.createdAt)}
              </button>
            </li>
          ))}
        </ul>
      )}
    </Sheet>
  )
}

function ShelfRow({ item, onOpenFile, onOpenChat }: { item: ShelfItem; onOpenFile: () => void; onOpenChat: () => void }) {
  if (item.kind === 'message') {
    return (
      <button type="button" className="hq-shelf-main" onClick={onOpenChat}>
        <Star className="a-ic" aria-hidden="true" />
        <span>
          <b>{item.by === 'you' ? t('shelf_saved_you') : t('shelf_saved_hq')}</b>
          <span className="a-cap a-muted">{item.name}</span>
        </span>
      </button>
    )
  }
  if (item.kind === 'file' && item.path) {
    return (
      <Link to="/notes/$" params={{ _splat: item.path }} onClick={onOpenFile} className="hq-shelf-main" title={t('chat_open_file', { name: item.name })}>
        <FileText className="a-ic" aria-hidden="true" />
        <span>
          <b>{item.name}</b>
          {item.size !== undefined && item.size > 0 && <span className="a-cap a-muted">{formatBytes(item.size)}</span>}
        </span>
      </Link>
    )
  }
  const safe = isWebUrl(item.name)
  return (
    <a className="hq-shelf-main" href={safe ? item.name : undefined} target="_blank" rel="noopener noreferrer nofollow" aria-disabled={!safe}>
      <ExternalLink className="a-ic" aria-hidden="true" />
      <span>
        <b>{linkHost(item.name)}</b>
        <span className="a-cap a-muted hq-shelf-url">{item.name}</span>
      </span>
    </a>
  )
}
