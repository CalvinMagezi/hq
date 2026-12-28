import './search.css'
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate, useRouterState } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Search, X } from 'lucide-react'
import { t, tn } from '~/strings'
import { useHQStore } from '~/store/hqStore'
import { useWorkPane } from '~/store/workPaneStore'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import { useThreadStore } from '~/store/threadStore'
import { hqAnswers, useSharedConnection } from '~/lib/connection'
import { useEdition } from '~/lib/edition'
import { openNewMeeting } from '~/lib/newMeeting'
import { globalSessionsApi } from '~/lib/sessionsApi'
import { searchHelperRuns } from '~/lib/helperRunsApi'
import { fromHelperRun, helperStatusLabel } from '~/lib/subagentHelpers'
import { STATUS_LABELS } from '~/lib/tasksApi'
import { agentName, computerName } from '~/lib/names'
import { sessionTitle, statusInfo } from '~/lib/workbench'
import { clockTime, dayAndTime, relTime } from '~/lib/time'
import { toastUndo } from '~/lib/toast'
import { currentHqId } from '~/lib/savedCopy'
import { mainDraftKey, restoreDraft } from '~/components/chat/draftStore'
import {
  ASK_MAX,
  LITE_SCOPES,
  SCOPES,
  SEARCH_DEBOUNCE_MS,
  foundParts,
  folderLabel,
  folderTrail,
  matchChats,
  messageRow,
  matchHelpers,
  matchTasks,
  readRecent,
  searchFailureLine,
  topFolders,
  visibleRows,
  withRecent,
  writeRecent,
  type SearchScope,
} from '~/lib/search'
import { getNote, getNoteTree, type SearchHit } from '~/lib/vaultApi'
import { doActions, matchActions, matchFolders, previewAllowed, previewLines, type DoAction, type DoId } from '~/lib/palette'
import { plainText } from '~/lib/replyText'
import { useVaultSearch } from './useVaultSearch'
import { rememberSearch } from '~/lib/searchBack'
import { parseTagQuery, searchByTag } from '~/lib/tagSearch'
import { useVaultTopicsOn } from '~/lib/vaultTopics'
import { useKeyWords } from '~/lib/keyWords'
import { MIN_SEARCH_CHARS, searchThreads, type MessageHit } from '~/lib/threadSearchApi'
import { useTopicsConfig } from '~/components/chat/useTopicsFeed'
import { lockNow, unlockToken } from '~/lib/appLock'
import { snippetWords } from '~/lib/snippetWords'

type Kind = Exclude<SearchScope, 'all'> | 'do'
/** A `#tag` search groups the topic, its notes and its messages. */
type TagKind = 'topic' | 'notes' | 'messages'
type TagFilter = 'all' | TagKind
const TAG_FILTERS: TagFilter[] = ['all', 'notes', 'messages', 'topic']
const TAG_CHIP_KEYS = { all: 'search_chip_all', notes: 'search_chip_notes', messages: 'search_chip_messages', topic: 'search_tag_topic' } as const
const TAG_GROUP_KEYS = { topic: 'search_tag_topic', notes: 'search_chip_notes', messages: 'search_chip_messages' } as const

interface Row {
  id: string
  title: string
  sub: string
  trail?: string
  pill?: string
  open: () => void
  /** Shift Enter: shows it in the chat's work pane instead, when that makes sense. */
  openInPane?: () => void
  /** What the preview shows before it is opened. */
  preview?: { kind: string; note?: string; text?: string }
  /** The action's chord, drawn on its row. */
  keys?: string
  /** Opens over the page without leaving it, so there is no Back to mark. */
  stays?: boolean
}

export interface OpenDetail {
  scope?: SearchScope
  folder?: string
  q?: string
  scroll?: number
}

const CHIP_KEYS = {
  all: 'search_chip_all',
  notes: 'search_chip_notes',
  tasks: 'search_chip_tasks',
  chats: 'search_chip_chats',
  helpers: 'search_chip_helpers',
} as const

const FIELD_KEYS = {
  all: 'search_field_all',
  notes: 'search_field_notes',
  tasks: 'search_field_tasks',
  chats: 'search_field_chats',
  helpers: 'search_field_helpers',
} as const

const NONE_KEYS = {
  notes: 'search_none_notes',
  tasks: 'search_none_tasks',
  chats: 'search_none_chats',
  helpers: 'search_none_helpers',
} as const

function Found({ text, query }: { text: string; query: string }) {
  return (
    <>
      {foundParts(text, query).map((p, i) => (p.found ? <mark key={i}>{p.text}</mark> : <Fragment key={i}>{p.text}</Fragment>))}
    </>
  )
}


/** What `SearchPanel` needs from its host: a found message is shown over the page after the panel closes. */
interface Props {
  start: OpenDetail
  close: () => void
  /** `back` is the search as it was left, so closing the message returns to the list. */
  showMessage: (hit: MessageHit, back: OpenDetail) => void
}

export function SearchPanel({ start, close, showMessage }: Props) {
  const keys = useKeyWords()
  const lite = useEdition() === 'lite'
  const scopes = lite ? LITE_SCOPES : SCOPES
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const connection = useSharedConnection()
  const inputRef = useRef<HTMLInputElement>(null)
  const [scope, setScope] = useState<SearchScope>(start.folder ? 'notes' : (start.scope ?? 'all'))
  const [folder, setFolder] = useState<string | null>(start.folder ?? null)
  const [expanded, setExpanded] = useState<Kind | null>(null)
  const [selected, setSelected] = useState(0)
  // With nothing typed no row is chosen until an arrow key or the pointer moves, so Enter does nothing by surprise.
  const [moved, setMoved] = useState(false)
  const hqId = currentHqId()
  const [recent, setRecent] = useState(() => readRecent(hqId))

  const notes = useVaultSearch(() => undefined, folder, start.q)
  const { query, setQuery, again } = notes
  const typed = query.trim().length > 0

  const tasks = useHQStore((s) => s.tasks)
  const threads = useThreadStore((s) => s.threads)
  const helpersQuery = useQuery({
    queryKey: ['search', 'helpers'],
    queryFn: () => globalSessionsApi.list({}),
    enabled: !lite,
    staleTime: 30_000,
  })

  useEffect(() => {
    inputRef.current?.focus()
  }, [])

  // Folders match too: typing part of a path lists the folder. The tree is one cached request.
  const treeQuery = useQuery({
    queryKey: ['search', 'tree'],
    queryFn: () => getNoteTree('Notebooks'),
    enabled: typed && (scope === 'all' || scope === 'notes'),
    staleTime: 60_000,
  })
  const onChat = useRouterState({ select: (r) => r.location.pathname.startsWith('/chat') })
  const activeThreadId = useThreadStore((st) => st.activeThreadId)
  const inChat = onChat && !!activeThreadId

  // HQ coming back runs a search that failed again, without a tap.
  const wasFailed = useRef(false)
  useEffect(() => {
    if (hqAnswers(connection) && wasFailed.current) again()
    wasFailed.current = notes.failed
  }, [connection, notes.failed, again])

  const wantsNotes = scope === 'all' || scope === 'notes'
  const wantsChats = !lite && (scope === 'all' || scope === 'chats')
  const wantsTasks = scope === 'all' || scope === 'tasks'
  const wantsHelpers = !lite && (scope === 'all' || scope === 'helpers')
  const notesFailed = typed && wantsNotes && notes.failed

  const [debouncedQuery, setDebouncedQuery] = useState(query)
  useEffect(() => {
    const id = window.setTimeout(() => setDebouncedQuery(query), SEARCH_DEBOUNCE_MS)
    return () => window.clearTimeout(id)
  }, [query])

  const helperRunsQuery = useQuery({
    queryKey: ['search', 'helper-runs', debouncedQuery.trim()],
    queryFn: () => searchHelperRuns(debouncedQuery.trim()).catch(() => ({ runs: [], count: 0 })),
    enabled: !lite && wantsHelpers && debouncedQuery.trim().length > 0,
    staleTime: 10_000,
  })

  // What was said, found by its words: a chat's title alone says nothing about one long chat.
  const said = debouncedQuery.trim()
  const chatQuery = useQuery({
    queryKey: ['search', 'messages', said],
    queryFn: async () => {
      const result = await searchThreads(said)
      // Private chats were left out though this app holds an unlock: the server ended it, so lock.
      if (result.privateHidden && unlockToken()) lockNow()
      return result
    },
    enabled: wantsChats && said.length >= MIN_SEARCH_CHARS && !said.startsWith('#'),
    staleTime: 10_000,
    retry: false,
  })
  const chatsWaiting = wantsChats && typed && query.trim().length >= MIN_SEARCH_CHARS && (said !== query.trim() || chatQuery.isFetching)
  const topicsShown = useTopicsConfig(wantsChats).on

  // `#tag` makes the field a topic search: the topic, its notes and its messages, grouped.
  const topicsOn = useVaultTopicsOn()
  const tagQuery = topicsOn && !lite ? parseTagQuery(query) : null
  const tagTyped = topicsOn && !lite ? parseTagQuery(debouncedQuery) : null
  const tagFound = useQuery({
    queryKey: ['search', 'tag', tagTyped?.tag ?? '', tagTyped?.words ?? ''],
    queryFn: () => searchByTag(tagTyped!),
    enabled: tagTyped !== null,
    staleTime: 10_000,
    retry: false,
  })
  const [tagFilter, setTagFilter] = useState<TagFilter>('all')
  const tagName = tagQuery?.tag
  // A new tag starts from the whole result again.
  useEffect(() => setTagFilter('all'), [tagName])

  const taskHits = useMemo(() => (typed && wantsTasks ? matchTasks(tasks, query) : []), [typed, wantsTasks, tasks, query])
  const helperHits = useMemo(
    () => (typed && wantsHelpers ? matchHelpers(helpersQuery.data ?? [], query) : []),
    [typed, wantsHelpers, helpersQuery.data, query],
  )
  // The one main chat is left out by title: its messages are what is searched.
  const chatHits = useMemo(() => (typed && wantsChats ? matchChats(threads, query).filter((x) => !x.main) : []), [typed, wantsChats, threads, query])
  const messageHits = typed && wantsChats && said === query.trim() ? (chatQuery.data?.messages ?? []) : []
  const noteHits: SearchHit[] = typed && wantsNotes && !notes.failed ? notes.results : []
  const folderHits = useMemo(() => (typed && wantsNotes ? matchFolders(treeQuery.data?.tree, query) : []), [typed, wantsNotes, treeQuery.data, query])

  const listRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (start.scroll && listRef.current) listRef.current.scrollTop = start.scroll
  }, [start.scroll, noteHits.length, taskHits.length])

  const go = useCallback(
    (row: Row) => {
      setRecent((r) => writeRecent(hqId, withRecent(r, query)))
      if (query.trim() && !row.stays) rememberSearch({ q: query, scope, folder, scroll: listRef.current?.scrollTop ?? 0 })
      close()
      row.open()
    },
    [hqId, query, scope, folder, close],
  )

  const runAction = useCallback(
    (id: DoId) => {
      switch (id) {
        case 'new-note':
          // The capture box takes focus when it opens; wait for this panel to hand focus back first.
          window.setTimeout(() => window.dispatchEvent(new CustomEvent('hq:open-quick-note')), 60)
          break
        case 'new-meeting':
          void openNewMeeting(navigate, queryClient)
          break
        case 'new-chat':
          void navigate({ to: '/chat', search: { compose: '1' } })
          break
        case 'pane':
          if (activeThreadId) useWorkPane.getState().toggle(activeThreadId)
          break
        case 'go-vault':
          void navigate({ to: '/notes' })
          break
        case 'go-chat':
          void navigate({ to: '/chat', search: {} })
          break
        case 'go-inbox':
          void navigate({ to: '/inbox' })
          break
        case 'go-screens':
          void navigate({ to: '/screen' })
          break
        case 'go-settings':
          void navigate({ to: '/settings' })
          break
      }
    },
    [navigate, activeThreadId, queryClient],
  )

  /** Nothing matched well, or the person wants HQ's answer: a new chat opens with the words ready to send. */
  const askQuestion = useCallback(() => {
    restoreDraft(mainDraftKey(), query.trim())
    void navigate({ to: '/chat', search: { compose: '1' } })
  }, [query, navigate])

  const doRows = useMemo<Row[]>(() => {
    const actions = doActions({ inChat, lite })
    const shownActions = typed ? matchActions(actions, query, (a: DoAction) => t(a.label)) : actions
    const out: Row[] = shownActions.map((a) => ({ id: `do:${a.id}`, title: t(a.label), sub: '', keys: a.keys, open: () => runAction(a.id) }))
    // The field never ends on an empty "no results": asking HQ is always the next step, and costs nothing until Enter.
    if (typed && !lite) {
      out.push({
        id: 'do:ask',
        title: t('palette_ask', { query: query.trim() }),
        sub: t('palette_ask_line'),
        open: askQuestion,
        preview: { kind: t('search_group_do'), text: t('palette_ask_line') },
      })
    }
    return out
  }, [inChat, lite, typed, query, runAction, askQuestion])

  const rows = useMemo<Record<Kind, Row[]>>(
    () => ({
      notes: [
        ...folderHits.map((f) => ({
          id: `folder:${f.path}`,
          title: f.trail,
          sub: t('palette_folder'),
          open: () => void navigate({ to: '/notes/$', params: { _splat: f.path } }),
          preview: { kind: t('palette_folder'), text: f.path },
        })),
        ...noteHits.map((h) => ({
          id: `note:${h.notePath}`,
          title: h.title,
          trail: folderTrail(h.notePath.split('/').slice(0, -1).join('/')),
          sub: snippetWords(h.snippet),
          open: () => void navigate({ to: '/notes/$', params: { _splat: h.notePath } }),
          // A Peek over the chat, so the person can read the note and drop straight back into the thread.
          openInPane: inChat ? () => void useVaultNoteStore.getState().openNote(h.notePath) : undefined,
          preview: { kind: t('chat_kind_note'), note: h.notePath, text: snippetWords(h.snippet) },
        })),
      ],
      tasks: taskHits.map((x) => ({
        id: `task:${x.id}`,
        title: x.title,
        sub: t('search_task_line', { id: x.display_id, status: STATUS_LABELS[x.status] }),
        open: () => void navigate({ to: '/tasks/$id', params: { id: x.id } }),
      })),
      chats: [
        ...chatHits.map((x) => ({
          id: `chat:${x.threadId}`,
          title: x.title,
          sub: [relTime(x.updatedAt), x.lastMessagePreview].filter(Boolean).join(' · '),
          open: () => void navigate({ to: '/chat/$id', params: { id: x.threadId } }),
        })),
        ...messageHits.map((m) => {
          const words = messageRow(m)
          const topic = topicsShown ? m.topic : undefined
          return {
            id: `message:${m.messageId}`,
            ...words,
            stays: !topic,
            open: () =>
              topic
                ? void navigate({ to: '/topics/$id', params: { id: topic.id }, search: { at: m.messageId } })
                : showMessage(m, { q: query, scope, scroll: listRef.current?.scrollTop ?? 0 }),
            preview: { kind: t('search_chip_messages'), text: words.sub },
          }
        }),
      ],
      do: doRows,
      helpers: [
        ...(typed && wantsHelpers ? (helperRunsQuery.data?.runs ?? []) : []).map((run) => {
          const mapped = fromHelperRun(run)
          const stateWord = helperStatusLabel(mapped.status)
          return {
            id: `helper-run:${run.id}`,
            title: mapped.name,
            sub: [stateWord, mapped.goal].filter(Boolean).join(' · '),
            pill: mapped.status === 'needs_look' || mapped.status === 'failed' ? stateWord : undefined,
            open: () => {
              if (run.thread_id) {
                useWorkPane.getState().showTab(run.thread_id, 'helpers')
                void navigate({ to: '/chat/$id', params: { id: run.thread_id } })
              } else {
                void navigate({ to: '/chat', search: {} })
              }
            },
          }
        }),
        ...helperHits.map((s) => {
          const info = statusInfo(s)
          return {
            id: `helper:${s.id}`,
            title: sessionTitle(s),
            sub: t('search_helper_line', { agent: agentName(s.harness), computer: computerName(s.host), state: info.word }),
            pill: info.warn || info.agent === 'blocked' ? info.word : undefined,
            open: () => void navigate({ to: '/helpers/$id', params: { id: s.id } }),
          }
        }),
      ],
    }),
    [noteHits, folderHits, taskHits, chatHits, messageHits, helperHits, helperRunsQuery.data, typed, wantsHelpers, doRows, navigate, inChat, activeThreadId, topicsShown, showMessage, query, scope],
  )

  const tagData = tagQuery ? tagFound.data : undefined
  const tagRows = useMemo<Record<TagKind, Row[]>>(() => {
    const out: Record<TagKind, Row[]> = { topic: [], notes: [], messages: [] }
    if (!tagData) return out
    const openTopic = (id: string) => () => void navigate({ to: '/topics/$id', params: { id } })
    const found = tagData.topic ? [tagData.topic] : tagData.candidates
    out.topic = found.map((x) => ({
      id: `topic:${x.id}`,
      title: `#${x.tag}`,
      sub: tagData.topic ? [x.name, tn('topic_search_notes', tagData.noteTotal), tn('topic_messages', x.messageCount)].join(' · ') : x.name,
      open: openTopic(x.id),
      preview: { kind: t('search_tag_topic'), text: x.name },
    }))
    out.notes = tagData.notes.map((n) => ({
      id: `tagnote:${n.path}`,
      title: n.title || n.path.split('/').pop()?.replace(/\.md$/, '') || n.path,
      trail: folderTrail(n.path.split('/').slice(0, -1).join('/')),
      sub: '',
      open: () => void navigate({ to: '/notes/$', params: { _splat: n.path } }),
      preview: { kind: t('chat_kind_note'), note: n.path },
    }))
    const topicId = tagData.topic?.id
    out.messages = tagData.messages.map((m) => ({
      id: `tagmsg:${m.messageId}`,
      title: t('topic_search_hit', { tag: tagData.topic?.tag ?? '', date: dayAndTime(m.createdAt) }),
      sub: m.snippet.map((part) => part.text).join(''),
      open: () => void (topicId ? navigate({ to: '/topics/$id', params: { id: topicId }, search: { at: m.messageId } }) : navigate({ to: '/chat' })),
      preview: { kind: t('search_chip_messages'), text: m.snippet.map((part) => part.text).join('') },
    }))
    return out
  }, [tagData, navigate])

  const order: Kind[] = scope === 'all' ? ['notes', 'tasks', 'chats', 'helpers', 'do'] : [scope]
  const tagOrder: TagKind[] = tagFilter === 'all' ? ['topic', 'notes', 'messages'] : [tagFilter]
  const shown: { kind: Kind | TagKind; heading: string; all: Row[]; rows: Row[] }[] = tagQuery
    ? tagOrder.map((kind) => ({ kind, heading: t(TAG_GROUP_KEYS[kind]), all: tagRows[kind], rows: tagRows[kind] }))
    : order.map((kind) => ({
        kind,
        heading: kind === 'do' ? t('search_group_do') : t(CHIP_KEYS[kind]),
        all: rows[kind],
        rows: visibleRows(rows[kind], scope !== 'all' || expanded === kind || kind === 'do'),
      }))
  const flat = shown.flatMap((g) => g.rows)
  const active = !typed && !moved ? -1 : Math.min(selected, Math.max(flat.length - 1, 0))
  const total = tagQuery ? tagRows.topic.length + tagRows.notes.length + tagRows.messages.length : rows.notes.length + rows.tasks.length + rows.chats.length + rows.helpers.length
  const tagWorking = tagQuery !== null && (tagFound.isFetching || tagFound.data === undefined) && !tagFound.isError

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      close()
    } else if (e.key === 'ArrowDown') {
      e.preventDefault()
      setMoved(true)
      setSelected((i) => (flat.length ? (!moved && !typed ? 0 : (i + 1) % flat.length) : 0))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setMoved(true)
      setSelected((i) => (flat.length ? (i - 1 + flat.length) % flat.length : 0))
    } else if (e.key === 'Enter' && e.ctrlKey && typed && !lite) {
      // Ask HQ straight away, whatever row is chosen. Tab stays with the scope chips so they can be reached by keyboard.
      e.preventDefault()
      go({ id: 'do:ask', title: '', sub: '', open: askQuestion })
    } else if (e.key === 'Enter' && flat[active]) {
      e.preventDefault()
      const row = flat[active]
      // Shift Enter shows it in the work pane beside the chat, when there is one.
      if (e.shiftKey && row.openInPane) go({ ...row, open: row.openInPane })
      else go(row)
    }
  }

  const pickScope = (next: SearchScope) => {
    setScope(next)
    setExpanded(null)
    setSelected(0)
  }

  const clearRecent = () => {
    const before = recent
    setRecent(writeRecent(hqId, []))
    toastUndo(t('search_recent_cleared'), async () => setRecent(writeRecent(hqId, before)), t('search_recent'))
  }

  const askNotes = noteHits.slice(0, ASK_MAX)
  // Chat has no attach seam yet: the notes go into the new chat's draft as note references.
  const ask = () => {
    restoreDraft(mainDraftKey(), askNotes.map((h) => `\`${h.notePath}\``).join('\n'))
    close()
    void navigate({ to: '/chat', search: { compose: '1' } })
  }

  const folders = scope === 'notes' && !folder ? topFolders(notes.results) : []
  const placeholder = lite
    ? t('search_field_lite')
    : folder
      ? t('search_field_notes_in', { folder: folderLabel(folder) })
      : scope === 'notes' && topicsOn
        ? t('search_field_notes_tag')
        : t(FIELD_KEYS[scope])
  const savedAt = helpersQuery.dataUpdatedAt ? clockTime(helpersQuery.dataUpdatedAt) : null
  const countOf = (s: SearchScope) => (s === 'all' ? total : rows[s].length)
  const countKnown = (s: SearchScope) => typed && !(notesFailed && (s === 'notes' || s === 'chats')) && !(chatsWaiting && (s === 'chats' || s === 'all'))
  const listId = 'hq-search-list'

  return (
    <>
      <div className="a-scrim sr-scrim" onClick={close} />
      <div role="dialog" aria-modal="true" aria-label={t('search_open_label')} className="sr-panel">
        <div className="sr-top">
          <label className="a-search">
          <Search className="a-ic sm" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded={flat.length > 0}
            aria-controls={listId}
            aria-activedescendant={flat.length > 0 ? `hq-search-row-${active}` : undefined}
            aria-label={placeholder}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value)
              setSelected(0)
            }}
            onKeyDown={onKeyDown}
            placeholder={placeholder}
            enterKeyHint="go"
          />
          </label>
          <button type="button" onClick={close} aria-label={t('search_close')} className="a-ib">
            <X className="a-ic" aria-hidden="true" />
          </button>
        </div>

        {tagQuery ? (
          <div role="tablist" aria-label={t('search_chips_label')} className="a-chips sr-chips">
            {TAG_FILTERS.map((f) => (
              <button key={f} type="button" role="tab" aria-selected={tagFilter === f} className={`a-chip${tagFilter === f ? ' is-on' : ''}`} onClick={() => { setTagFilter(f); setSelected(0) }}>
                {t(TAG_CHIP_KEYS[f])}
                {tagData && <em>{f === 'all' ? total : tagRows[f].length}</em>}
              </button>
            ))}
          </div>
        ) : (
        <div role="tablist" aria-label={t('search_chips_label')} className="a-chips sr-chips">
          {scopes.map((s) => (
            <button key={s} type="button" role="tab" aria-selected={scope === s} className={`a-chip${scope === s ? ' is-on' : ''}`} onClick={() => pickScope(s)}>
              {t(CHIP_KEYS[s])}
              {countKnown(s) && <em>{countOf(s)}</em>}
            </button>
          ))}
          {folder && (
            <button type="button" className="a-chip is-on" onClick={() => setFolder(null)} aria-label={t('search_chip_in_folder_clear', { folder: folderLabel(folder) })}>
              {t('search_chip_in_folder', { folder: folderLabel(folder) })} <X className="a-ic xs" aria-hidden="true" />
            </button>
          )}
          {folders.length > 0 && (
            <>
              <button type="button" className="a-chip is-on" aria-pressed="true">
                {t('search_chip_all_folders')}
              </button>
              {folders.map((f) => (
                <button key={f.folder} type="button" className="a-chip" onClick={() => setFolder(f.folder)}>
                  {f.folder} <em>{f.count}</em>
                </button>
              ))}
            </>
          )}
        </div>
        )}

        {folder && (
          <p className="sr-note">
            {t('search_folder_note', { folder: folderTrail(folder) })}
          </p>
        )}

        <div className="sr-split">
        {/* The rows sit in sections with buttons of their own, so the list names its rows instead of holding them. */}
        <div id={listId} role="listbox" aria-label={t('search_results_label')} aria-owns={flat.length > 0 ? flat.map((_, i) => `hq-search-row-${i}`).join(' ') : undefined} />
        <div ref={listRef} className="sr-body">
          {!typed && (
            <div>
              {recent.length > 0 && (
                <div>
                  <div className="sr-recent">
                    <p className="a-body-b">{t('search_recent')}</p>
                    <button type="button" className="a-btn quiet compact" onClick={clearRecent}>
                      {t('search_recent_clear')}
                    </button>
                  </div>
                  <ul>
                    {recent.map((r) => (
                      <li key={r} className="a-row">
                        <button type="button" className="a-row-main" onClick={() => setQuery(r)}>
                          <b>{r}</b>
                        </button>
                        <button type="button" className="a-ib sm" aria-label={t('search_recent_remove', { query: r })} onClick={() => setRecent(writeRecent(hqId, recent.filter((x) => x !== r)))}>
                          <X className="a-ic xs" aria-hidden="true" />
                        </button>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
              <p className="a-body-sm a-muted sr-pad">{scope === 'notes' ? t('search_hint_notes') : t('search_hint_empty')}</p>
              {lite && <p className="a-cap a-muted sr-pad">{t('search_lite_note')}</p>}
            </div>
          )}

          {notesFailed && !tagQuery && (
            <div className="sr-down" role="status">
              <p className="a-warn-t">{searchFailureLine(connection, lite)}</p>
              {!lite && savedAt && <p className="a-muted">{t('search_saved_note', { time: savedAt })}</p>}
              {!lite && <p className="a-muted">{t('search_back_note')}</p>}
            </div>
          )}

          {typed && !tagQuery && wantsNotes && notes.isLoading && !notes.failed && (
            <p className="a-loading sr-pad" role="status">
              <span className="a-spin" aria-hidden="true" />
              {t('search_loading')}
            </p>
          )}

          {tagQuery && tagWorking && (
            <p className="a-loading sr-pad" role="status">
              <span className="a-spin" aria-hidden="true" />
              {t('search_loading')}
            </p>
          )}
          {tagQuery && tagFound.isError && (
            <p className="a-warn-t sr-pad" role="alert">
              {t('search_tag_failed')}
            </p>
          )}
          {tagQuery && !tagWorking && !tagFound.isError && tagData && !tagData.topic && tagData.candidates.length === 0 && (
            <p className="a-body-sm a-muted sr-pad">{t('search_tag_unknown', { tag: tagQuery.tag })}</p>
          )}
          {tagQuery && tagData?.topic && tagData.partial && <p className="a-cap a-muted sr-pad">{t('topic_notes_partial')}</p>}
          {tagQuery && tagData?.messagesFailed && <p className="a-cap a-muted sr-pad">{t('search_tag_messages_failed')}</p>}
          {tagQuery && !tagWorking && tagData?.topic && total === 1 && tagRows.notes.length === 0 && tagRows.messages.length === 0 && (
            <p className="a-body-sm a-muted sr-pad">{t('search_tag_nothing', { tag: tagQuery.tag })}</p>
          )}
          {!tagQuery && chatQuery.data?.partial && messageHits.length > 0 && <p className="a-cap a-muted sr-pad">{t('search_messages_partial')}</p>}
          {!tagQuery && chatQuery.isError && wantsChats && !notesFailed && (
            <p className="a-warn-t sr-pad" role="alert">
              {t('chat_search_failed')}
            </p>
          )}
          {typed && !tagQuery && !notes.isLoading && !chatsWaiting && total === 0 && !notesFailed && (
            <div className="a-empty">
              {scope === 'all' ? (
                <>
                  <b>{t('search_none_any')}</b>
                  <p>{t('search_none_try')}</p>
                </>
              ) : (
                <>
                  <b>{t(NONE_KEYS[scope])}</b>
                  <button type="button" className="a-btn secondary" onClick={() => pickScope('all')}>
                    {t('search_everything')}
                  </button>
                </>
              )}
            </div>
          )}

          {shown.map((g, gi) => {
              if (g.kind !== 'do' && !typed) return null
              if (g.all.length === 0) return null
              const offset = shown.slice(0, gi).reduce((n, x) => n + x.rows.length, 0)
              const heading = g.heading
              return (
                <section key={g.kind} aria-label={t('search_group_label', { kind: heading, n: g.all.length })}>
                  <h3 className="sr-grp">
                    {heading} {g.kind !== 'do' && <span className="a-count">{g.all.length}</span>}
                  </h3>
                  {g.rows.map((r, i) => {
                    const idx = offset + i
                    const on = idx === active
                    return (
                      <div
                        key={r.id}
                        id={`hq-search-row-${idx}`}
                        role="option"
                        aria-selected={on}
                        onClick={() => go(r)}
                        onMouseMove={() => {
                          setMoved(true)
                          setSelected(idx)
                        }}
                        className="a-row sr-hit"
                      >
                        <span className="a-row-main">
                          <b>
                            <Found text={r.title} query={query} />
                          </b>
                          {r.trail && <span className="sr-trail">{r.trail}</span>}
                          {r.sub && (
                            <span>
                              <Found text={r.sub} query={query} />
                            </span>
                          )}
                        </span>
                        {r.keys && <span className="a-cap a-muted sr-keys">{keys(r.keys)}</span>}
                        {r.pill && <span className="a-state needs">{r.pill}</span>}
                      </div>
                    )
                  })}
                  {!tagQuery && g.kind !== 'do' && g.all.length > g.rows.length && (
                    <button
                      type="button"
                      className="a-btn quiet compact sr-pad"
                      onClick={() => {
                        if (g.kind === 'do' || g.kind === 'topic' || g.kind === 'messages') return
                        pickScope(g.kind)
                        setExpanded(g.kind)
                      }}
                    >
                      {t('search_show_all', { n: g.all.length })}
                    </button>
                  )}
                  {!tagQuery && g.kind === 'notes' && !lite && askNotes.length > 0 && (
                    <div className="sr-ask">
                    <button type="button" className="a-btn secondary compact" onClick={ask}>
                      {noteHits.length === 1
                        ? t('search_ask_one')
                        : noteHits.length > ASK_MAX
                          ? t('search_ask_first', { n: ASK_MAX })
                          : t('search_ask_some', { n: noteHits.length })}
                    </button>
                    </div>
                  )}
                </section>
              )
            })}

        </div>
        <PalettePreview row={flat[active]} query={query} />
        </div>

        <div className="sr-foot">
          <span>{t('search_key_up_down')}</span>
          <span>{t('search_key_enter')}</span>
          {inChat && <span>{keys(t('search_key_pane'))}</span>}
          {!lite && <span>{keys(t('search_key_ask'))}</span>}
          <span>{t('search_key_tab')}</span>
          <span>{t('search_key_esc')}</span>
        </div>
      </div>
    </>
  )
}

/** A read-only look at the highlighted result before it opens: what it is, where it lives, and its first lines. */
function PalettePreview({ row, query }: { row: Row | undefined; query: string }) {
  const note = row?.preview?.note
  const [ready, setReady] = useState(false)
  // Only the row that stays highlighted for a moment is fetched, so moving down the list costs nothing.
  useEffect(() => {
    setReady(false)
    if (!note) return
    const timer = window.setTimeout(() => setReady(true), 250)
    return () => window.clearTimeout(timer)
  }, [note])
  const connection = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection
  const full = useQuery({
    queryKey: ['pane-note', note],
    queryFn: () => getNote(note ?? ''),
    enabled: !!note && ready && previewAllowed(connection),
    staleTime: 60_000,
    retry: false,
  })
  const lines = full.data ? previewLines(full.data.content) : row?.preview?.text ? [row.preview.text] : []
  return (
    <aside className="sr-preview" aria-label={t('palette_preview_label')}>
      {row ? (
        <>
          <span className="a-cap a-muted">{row.preview?.kind ?? ''}</span>
          <b>
            <Found text={row.title} query={query} />
          </b>
          {row.trail && <span className="a-cap a-muted">{row.trail}</span>}
          {lines.length > 0 ? (
            <div className="sr-preview-lines">
              {lines.map((l, i) => (
                <p key={i}>{plainText(l)}</p>
              ))}
            </div>
          ) : (
            <p className="a-body-sm a-muted">{note && !full.isError ? t('palette_preview_loading') : t('palette_preview_none')}</p>
          )}
        </>
      ) : (
        <p className="a-body-sm a-muted">{t('palette_preview_none')}</p>
      )}
    </aside>
  )
}
