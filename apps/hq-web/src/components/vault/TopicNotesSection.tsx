import { useEffect, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { FileText, Folder, Loader2, Plus, X } from 'lucide-react'
import { t } from '~/strings'
import { Sheet } from '~/components/ui/Sheet'
import { getFolderList, searchNotes, type SearchHit } from '~/lib/vaultApi'
import { topicsApi, type NoteSource, type TopicDetail, type TopicNote, type TopicNotes } from '~/lib/topicsApi'
import { runAction } from '~/lib/topicActions'
import { shortAge } from '~/lib/time'
import { folderName } from '~/lib/vaultTopics'
import { folderChoices, folderTrail, noteName } from './noteRows'
import './notes.css'

const SRC_KEYS: Record<NoteSource, 'topic_note_src_owner' | 'topic_note_src_task' | 'topic_note_src_folder'> = {
  owner: 'topic_note_src_owner',
  task: 'topic_note_src_task',
  folder: 'topic_note_src_folder',
}
const PAGE = 50
const SEARCH_WAIT_MS = 250

interface Props {
  /** The topic as the page read it: its first notes and its folders. */
  detail: TopicDetail
  /** Asked after an add, remove, follow or unfollow, so the page reads the topic again. */
  onChanged: () => void
}

/** A quiet "add" for a sheet's rows: the row says what it is, the tap does it. */
function PickList({ children }: { children: React.ReactNode }) {
  return <div className="an-rows an-pick">{children}</div>
}

/** Search the Vault and tap a note to put it in the topic. */
function AddNoteSheet({ topicId, name, onClose, onAdded }: { topicId: string; name: string; onClose: () => void; onAdded: () => void }) {
  const [q, setQ] = useState('')
  const [load, setLoad] = useState<{ status: 'idle' } | { status: 'working' } | { status: 'failed' } | { status: 'ready'; hits: SearchHit[] }>({ status: 'idle' })
  useEffect(() => {
    const text = q.trim()
    if (!text) {
      setLoad({ status: 'idle' })
      return
    }
    let live = true
    setLoad({ status: 'working' })
    const timer = setTimeout(() => {
      searchNotes(text)
        .then((r) => live && setLoad({ status: 'ready', hits: r.results }))
        .catch(() => live && setLoad({ status: 'failed' }))
    }, SEARCH_WAIT_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [q])
  const add = async (hit: SearchHit) => {
    const out = await runAction(() => topicsApi.addNote(topicId, hit.notePath), () => t('vault_topic_done_add_note', { name }))
    if (out.ok) {
      onAdded()
      onClose()
    }
  }
  return (
    <Sheet title={t('topic_notes_add_title', { name })} placement="center" onClose={onClose}>
      <div className="hq-topic-picker">
        <input className="a-input" type="search" autoFocus data-autofocus value={q} placeholder={t('topic_notes_search')} aria-label={t('topic_notes_search')} onChange={(e) => setQ(e.target.value)} />
        {load.status === 'idle' && <p className="a-body-sm a-muted">{t('topic_notes_search_hint')}</p>}
        {load.status === 'working' && (
          <p className="a-body-sm a-muted" role="status">
            <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('search_loading')}
          </p>
        )}
        {load.status === 'failed' && (
          <p className="a-body-sm" role="alert">
            {t('topic_notes_search_failed')}
          </p>
        )}
        {load.status === 'ready' && load.hits.length === 0 && <p className="a-body-sm a-muted">{t('topic_notes_search_none')}</p>}
        {load.status === 'ready' && (
          <PickList>
            {load.hits.map((h) => (
              <button key={h.notePath} type="button" className="a-row" onClick={() => void add(h)}>
                <span className="a-av" aria-hidden="true">
                  <FileText className="a-ic" />
                </span>
                <span className="a-row-main">
                  <b>{h.title || noteName(h.notePath)}</b>
                  <span className="a-body-sm a-muted">{folderTrail(h.notePath)}</span>
                </span>
              </button>
            ))}
          </PickList>
        )}
      </div>
    </Sheet>
  )
}

/** Pick a folder of the Vault: every note in it, and below it, joins the topic. */
function BindFolderSheet({ topicId, name, bound, onClose, onBound }: { topicId: string; name: string; bound: string[]; onClose: () => void; onBound: () => void }) {
  const [q, setQ] = useState('')
  const [load, setLoad] = useState<{ status: 'working' } | { status: 'failed' } | { status: 'ready'; folders: string[] }>({ status: 'working' })
  useEffect(() => {
    let live = true
    getFolderList()
      .then((r) => live && setLoad({ status: 'ready', folders: r.folders }))
      .catch(() => live && setLoad({ status: 'failed' }))
    return () => {
      live = false
    }
  }, [])
  const choices = load.status === 'ready' ? folderChoices(load.folders).filter((f) => !bound.includes(f.path) && f.path.toLowerCase().includes(q.trim().toLowerCase())) : []
  const bind = async (path: string) => {
    const out = await runAction(() => topicsApi.bindFolder(topicId, path), () => t('vault_topic_done_bind', { name }))
    if (out.ok) {
      onBound()
      onClose()
    }
  }
  return (
    <Sheet title={t('topic_folders_bind_title', { name })} placement="center" onClose={onClose}>
      <div className="hq-topic-picker">
        <input className="a-input" type="search" value={q} placeholder={t('topic_folders_filter')} aria-label={t('topic_folders_filter')} onChange={(e) => setQ(e.target.value)} />
        {load.status === 'working' && (
          <p className="a-body-sm a-muted" role="status">
            <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('search_loading')}
          </p>
        )}
        {load.status === 'failed' && (
          <p className="a-body-sm" role="alert">
            {t('topic_folders_failed')}
          </p>
        )}
        {load.status === 'ready' && choices.length === 0 && <p className="a-body-sm a-muted">{t('topic_folders_none')}</p>}
        <PickList>
          {choices.map((f) => (
            <button key={f.path} type="button" className="a-row" style={{ paddingLeft: 16 + f.depth * 16 }} onClick={() => void bind(f.path)}>
              <span className="a-av" aria-hidden="true">
                <Folder className="a-ic" />
              </span>
              <span className="a-row-main">
                <b>{f.name}</b>
              </span>
            </button>
          ))}
        </PickList>
      </div>
    </Sheet>
  )
}

/** One note of the topic: where it is, how it came in, and the way to take it out. */
function NoteRow({ note, onRemove }: { note: TopicNote; onRemove: () => void }) {
  const name = note.title || noteName(note.path)
  return (
    <div className="an-pin-row">
      <Link to="/notes/$" params={{ _splat: note.path }} className="a-row">
        <span className="a-av" aria-hidden="true">
          <FileText className="a-ic" />
        </span>
        <span className="a-row-main">
          <b>{name}</b>
          <span className="a-body-sm a-muted">{[folderTrail(note.path), note.mtime ? shortAge(note.mtime) : '', t(SRC_KEYS[note.source])].filter(Boolean).join(' · ')}</span>
        </span>
      </Link>
      <button type="button" className="a-ib sm" aria-label={t('topic_note_remove', { name })} onClick={onRemove}>
        <X className="a-ic sm" aria-hidden="true" />
      </button>
    </div>
  )
}

/**
 * What the Vault holds for a topic: its notes (newest first, each saying how it came in), with add and take out, and the
 * folders it follows, with follow and stop. A note joins by a task, a followed folder or the owner's hand, never by its
 * words. Used on the topic page and in the topic pane beside the chat.
 */
export function TopicNotesSection({ detail, onChanged }: Props) {
  const { topic } = detail
  const [extra, setExtra] = useState<TopicNotes | null>(null)
  const [more, setMore] = useState<'idle' | 'working' | 'failed'>('idle')
  const [adding, setAdding] = useState(false)
  const [binding, setBinding] = useState(false)
  // A fresh read of the topic replaces whatever pages were fetched on top of the old one.
  useEffect(() => setExtra(null), [detail])

  const first = detail.notes
  const items = [...(first?.items ?? []), ...(extra?.items ?? [])]
  const total = extra?.total ?? first?.total ?? items.length
  const partial = (extra ?? first)?.partial === true

  const showMore = async () => {
    setMore('working')
    try {
      const page = await topicsApi.notes(topic.id, { limit: PAGE, offset: items.length })
      setExtra((prev) => ({ items: [...(prev?.items ?? []), ...page.items], total: page.total, partial: page.partial }))
      setMore('idle')
    } catch {
      setMore('failed')
    }
  }
  const takeOut = (note: TopicNote) => {
    void runAction(() => topicsApi.removeNote(topic.id, note.path), () => t('vault_topic_done_remove_note', { name: topic.name })).then((o) => o.ok && onChanged())
  }
  const unbind = (path: string) =>
    void runAction(() => topicsApi.unbindFolder(topic.id, path), () => t('vault_topic_done_unbind', { name: topic.name })).then((o) => o.ok && onChanged())

  return (
    <>
      <section aria-label={t('topic_notes_hd')} data-topic-notes>
        <p className="a-grp">
          {t('topic_notes_hd')}
          <em className="a-count">{total}</em>
        </p>
        <div className="l-row an-topic-acts">
          <button type="button" className="a-btn compact secondary" onClick={() => setAdding(true)}>
            <Plus className="a-ic" aria-hidden="true" />
            {t('topic_notes_add')}
          </button>
        </div>
        {items.length === 0 && <p className="a-body-sm a-muted">{t('topic_notes_empty')}</p>}
        {partial && <p className="a-cap a-muted">{t('topic_notes_partial')}</p>}
        {items.map((n) => (
          <NoteRow key={n.path} note={n} onRemove={() => takeOut(n)} />
        ))}
        {items.length < total && (
          <button type="button" className="a-btn quiet compact" disabled={more === 'working'} onClick={() => void showMore()}>
            {t('topic_notes_more')}
          </button>
        )}
        {more === 'failed' && (
          <p className="a-cap a-muted" role="alert">
            {t('topic_notes_failed')}
          </p>
        )}
      </section>
      <section aria-label={t('topic_folders_hd')} data-topic-folders>
        <p className="a-grp">
          {t('topic_folders_hd')}
          <em className="a-count">{detail.folders.length}</em>
        </p>
        <div className="l-row an-topic-acts">
          <button type="button" className="a-btn compact secondary" onClick={() => setBinding(true)}>
            <Folder className="a-ic" aria-hidden="true" />
            {t('topic_folders_bind')}
          </button>
        </div>
        {detail.folders.length === 0 && <p className="a-body-sm a-muted">{t('topic_folders_empty')}</p>}
        {detail.folders.map((f) => (
          <div key={f} className="an-pin-row">
            <Link to="/notes/$" params={{ _splat: f }} className="a-row">
              <span className="a-av" aria-hidden="true">
                <Folder className="a-ic" />
              </span>
              <span className="a-row-main">
                <b>{folderName(f)}</b>
                <span className="a-body-sm a-muted">{folderTrail(f)}</span>
              </span>
            </Link>
            <button type="button" className="a-ib sm" aria-label={t('topic_folder_unbind', { folder: folderName(f) })} onClick={() => unbind(f)}>
              <X className="a-ic sm" aria-hidden="true" />
            </button>
          </div>
        ))}
      </section>
      {adding && <AddNoteSheet topicId={topic.id} name={topic.name} onClose={() => setAdding(false)} onAdded={onChanged} />}
      {binding && <BindFolderSheet topicId={topic.id} name={topic.name} bound={detail.folders} onClose={() => setBinding(false)} onBound={onChanged} />}
    </>
  )
}
