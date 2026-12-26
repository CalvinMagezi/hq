import { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowLeft, ChevronRight, GitBranch, Loader2, Settings2, X } from 'lucide-react'
import { t, tn } from '~/strings'
import { feedMessages, feedRows, pendingTail } from '~/lib/topicsFeed'
import { WorkRow } from './WorkRow'
import { ChatBubble } from './ChatBubble'
import { IdText } from './IdChip'
import { quotedFor } from './MessageList'
import { sessionWorkInfo } from '~/lib/workRows'
import { withDays } from '~/lib/dayRows'
import { DayLabel } from './TopicRows'
import type { WatchedSession } from '~/lib/sessionsApi'
import type { TopicRef } from '~/lib/topicsApi'
import { pickable } from '~/lib/topicPick'
import type { OpenedTopic } from './useTopicsChat'
import { MoveBar, PickRow } from './FoldPicker'
import { runAction } from '~/lib/topicActions'
import { startersNow, topicsApi } from '~/lib/topicsApi'
import { TopicFixSheet } from './TopicFixSheet'
import { TopicNotesSection } from '../vault/TopicNotesSection'
import { usePicking } from './usePicking'
import { useTopicView } from './useTopicView'
import { useTopicChat, type WsSend } from './useTopicChat'
import { ChatApprovals } from './ChatApprovals'
import { ChatComposer } from './ChatComposer'
import { LiveTurnView } from './LiveTurnView'
import { newestSaved } from './useTopicsFeed'
import { loadMessages } from '~/lib/threadApi'
import type { useChatOutbox } from './useChatOutbox'
import type { useSharedConnection } from '~/lib/connection'
import { TopicOpenWork } from './TopicOpenWork'
import { TopicStands } from './TopicStands'
import { TopicStarters } from './TopicStarters'
import { showTopicChat } from '~/lib/chatsShown'

interface Props {
  opened: OpenedTopic
  sessions: WatchedSession[]
  connected: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: WsSend
  outbox: ReturnType<typeof useChatOutbox>
  /** Changes when the main chat saves a message, so the topic's page is read again. */
  latestSaved: string
  /** Where the arrow leads on a narrow screen: the main chat this pane lies over, or the list of topics. */
  backTo?: 'main' | 'topics'
  onClose: () => void
  /** Opens another topic here (after a merge). */
  onOpen: (topic: TopicRef) => void
}

const messageId = (id: string) => ({ 'data-mid': id })
/** How near the end a reader must be for new words to pull the view along. */
const FOLLOW_PX = 160
const atEnd = (body: HTMLElement) => FOLLOW_PX > body.scrollHeight - body.scrollTop - body.clientHeight

/**
 * One topic beside the chat: where it stands, everything said about it, and its own chat at the bottom. Replies here run
 * beside the main chat's, so neither waits for the other. Edit and regenerate are off here.
 */
export function TopicPane({ opened, sessions, connected, connState, send, outbox, latestSaved, backTo = 'main', onClose, onOpen }: Props) {
  const { topic } = opened
  // The chat's newest saved message: a reply ending there reads the topic's page again.
  const [chatSaved, setChatSaved] = useState('')
  const view = useTopicView(topic.id, opened.messageId, `${latestSaved}|${chatSaved}`)
  const chat = useTopicChat({ topicId: topic.id, known: view.detail?.topic.id === topic.id ? view.detail.topic.chat?.threadId : undefined, connected, connState, send, outbox })
  const bodyRef = useRef<HTMLDivElement>(null)
  const liveRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const placed = useRef(false)
  // Whether the reader was at the end when they last scrolled: what grows or shrinks after that does not change it.
  const following = useRef(true)
  const picking = usePicking()
  const [fixing, setFixing] = useState(false)

  // HQ is told this topic is in front of the owner, so what it says here is not new to them anywhere.
  useEffect(() => showTopicChat(chat.threadId), [chat.threadId])

  const newest = newestSaved(chat.messages)
  useEffect(() => setChatSaved(String(newest ?? '')), [newest])
  // What this chat holds that the topic's page has not listed yet. A page opened in the middle stays as it is.
  const tail = useMemo(() => (view.hasNewer ? [] : pendingTail(view.feed.items, chat.messages)), [view.feed.items, view.hasNewer, chat.messages])
  const rows = useMemo(() => withDays(feedRows(view.feed.items, tail)), [view.feed.items, tail])
  const lookup = useMemo(() => [...feedMessages(view.feed.items), ...tail], [view.feed.items, tail])
  const count = view.detail?.topic.messageCount ?? lookup.length
  const waiting = outbox.all.filter((e) => e.thread_id === chat.threadId || (e.payload as { topic?: string }).topic === topic.id)

  // Opened at a message: show it. Otherwise the newest is at the bottom, as in the chat.
  useEffect(() => {
    const body = bodyRef.current
    if (!body || view.load.status !== 'ready') return
    if (!placed.current) {
      placed.current = true
      const at = opened.messageId ? body.querySelector(`[data-mid="${CSS.escape(opened.messageId)}"]`) : null
      if (at) at.scrollIntoView({ block: 'center' })
      else body.scrollTop = body.scrollHeight
      if (opened.focus) inputRef.current?.focus({ preventScroll: true })
      return
    }
    // New words at the end follow the reader only when they were already at the end, or wrote them.
    const own = tail.length > 0 && tail[tail.length - 1].messageId.startsWith('local-')
    if (own || following.current) body.scrollTop = body.scrollHeight
  }, [view.load.status, rows.length, opened.messageId, opened.focus])
  useEffect(() => {
    placed.current = false
  }, [topic.id, opened.messageId])
  // A streaming reply grows, and a request that waits takes room below, without redrawing this pane: watch their sizes instead.
  useEffect(() => {
    const body = bodyRef.current
    const live = liveRef.current
    if (!body || !live || typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(() => {
      if (placed.current && following.current) body.scrollTop = body.scrollHeight
    })
    watch.observe(live)
    watch.observe(body)
    return () => watch.disconnect()
  }, [view.load.status])

  const d = view.detail
  // Only while nothing was said since HQ chose them, and never over the buttons a reply brought itself.
  const starters = view.load.status === 'ready' && !chat.running && !chat.quick && waiting.length === 0 ? startersNow(d?.starters, chat.messages.at(-1)?.messageId) : []
  const chips = [
    d && d.pullRequests.length > 0 ? tn('topic_chip_prs', d.pullRequests.length) : null,
    d && d.tasks.length > 0 ? tn('topic_chip_tasks', d.tasks.length) : null,
    d && d.sessions.length > 0 ? tn('topic_chip_helpers', d.sessions.length) : null,
  ].filter((c): c is string => c !== null)

  return (
    <section className="hq-topic" aria-label={topic.name} data-topic-pane={topic.id}>
      <div className="a-pane-head hq-topic-head">
        <button type="button" className="a-ib sm hq-topic-back" aria-label={t(backTo === 'topics' ? 'topic_chat_back' : 'topic_back_main')} onClick={onClose}>
          <ArrowLeft className="a-ic sm" aria-hidden="true" />
        </button>
        <GitBranch className="a-ic sm hq-topic-icon" aria-hidden="true" />
        <div className="hq-topic-title">
          <b className="a-body-sm-b">{topic.name}</b>
          <span className="a-cap a-muted">{`#${topic.tag} · ${tn('topic_head_meta', count)}`}</span>
        </div>
        {view.detail?.topic.state === 'settled' && (
          <button
            type="button"
            className="a-btn secondary compact"
            onClick={() => void runAction(() => topicsApi.bringBack(topic.id), () => t('topic_done_bring_back', { name: topic.name })).then((out) => out.ok && void view.retry())}
          >
            {t('topic_search_bring_back')}
          </button>
        )}
        {view.detail && (
          <button type="button" className="a-ib sm" aria-label={t('topic_fix_action')} aria-haspopup="dialog" onClick={() => setFixing(true)}>
            <Settings2 className="a-ic sm" aria-hidden="true" />
          </button>
        )}
        <button type="button" className="a-ib sm hq-topic-close" aria-label={t(backTo === 'topics' ? 'close' : 'topic_return_main')} title={t(backTo === 'topics' ? 'close' : 'topic_return_main')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>

      <div ref={bodyRef} className="hq-topic-body" onScroll={(e) => (following.current = atEnd(e.currentTarget))}>
        {view.load.status === 'loading' && (
          <p className="a-body-sm a-muted hq-topic-state" role="status">
            <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('topic_loading')}
          </p>
        )}
        {view.load.status === 'failed' && (
          <div className="hq-topic-state" role="alert">
            <p className="a-body-sm">{view.load.code === 'unknown_topic' ? t('topic_gone') : t('topic_failed')}</p>
            {view.load.code !== 'unknown_topic' && (
              <button type="button" className="a-btn secondary compact" onClick={() => void view.retry()}>
                {t('topic_retry')}
              </button>
            )}
          </div>
        )}
        {view.load.status === 'ready' && (
          <>
            {chips.length > 0 && (
              <div className="hq-topic-chips">
                {chips.map((c) => (
                  <span key={c} className="a-chip">
                    {c}
                  </span>
                ))}
              </div>
            )}
            <TopicStands summary={d?.summary} />
            {d?.notes && (
              <details className={d.notes.total + d.folders.length ? 'hq-topic-notes' : 'hq-topic-notes is-empty'}>
                <summary className="a-body-sm-b">
                  <ChevronRight className="a-ic sm hq-topic-notes-mark" aria-hidden="true" />
                  {t('topic_notes_and_folders')}
                  {d.notes.total + d.folders.length > 0 && <em className="a-count">{d.notes.total + d.folders.length}</em>}
                </summary>
                <TopicNotesSection detail={d} onChanged={() => void view.retry()} />
              </details>
            )}
            {view.feed.older && (
              <button type="button" className="a-btn quiet compact" onClick={() => void view.loadOlder()}>
                {t('topic_load_older')}
              </button>
            )}
            {rows.length === 0 && <p className="a-body-sm a-muted">{t('topic_empty')}</p>}
            {rows.map((row) => {
              if (row.kind === 'work') {
                const info = sessionWorkInfo(sessions, row.sessionId)
                return <WorkRow key={row.id} id={row.id} messages={row.messages} name={info.name} running={info.running} />
              }
              if (row.kind === 'day') return <DayLabel key={row.id} at={row.at} />
              if (row.kind !== 'message') return null
              const m = row.message
              return (
                <div key={m.messageId} className="hq-topic-mid" {...messageId(m.messageId)}>
                  <PickRow id={m.messageId} picking={picking} pickable={pickable(m)}>
                  <ChatBubble
                    quick={chat.quick?.messageId === m.messageId ? chat.quick.state : undefined}
                    onQuickPick={chat.quick?.messageId === m.messageId ? chat.pickQuick : undefined}
                    onQuickOther={chat.quick?.messageId === m.messageId ? () => inputRef.current?.focus() : undefined}
                    message={{ id: m.messageId, role: m.role, content: m.content, timestamp: m.createdAt, toolSteps: m.toolSteps, stepCredits: m.stepCredits, attachments: m.attachments, stopped: m.stopped, driver: m.driver, offRecord: m.offRecord, notice: m.notice, fromTopics: m.fromTopics, changedNotes: m.changedNotes, settingsCards: m.settingsCards, recordedVia: m.recordedVia, viaMcp: m.viaMcp, spoken: m.spoken, starred: m.starred }}
                    quoted={quotedFor(lookup, m.replyTo)}
                  />
                  </PickRow>
                </div>
              )
            })}
            {view.hasNewer && (
              <button type="button" className="a-btn quiet compact" onClick={() => void view.loadNewer()}>
                {t('topic_load_newer')}
              </button>
            )}
            {!view.hasNewer && !chat.running && <TopicOpenWork key={topic.id} compact={rows.length > 0} tasks={d?.tasks ?? []} onSay={(text) => void chat.submit(text)} />}
            <div ref={liveRef}>
              <LiveTurnView threadId={chat.threadId} onStop={chat.stop} />
            </div>
            {waiting.length > 0 && (
              <section className="hq-topic-wait" aria-label={t('topic_waiting_heading')}>
                <span className="a-grp">{t('topic_waiting_heading')}</span>
                {waiting.map((e) => (
                  <p key={e.client_id} className="a-body-sm">
                    <IdText text={(e.payload as { content: string }).content} />
                  </p>
                ))}
              </section>
            )}
          </>
        )}
      </div>

      {picking.active && <MoveBar topicId={topic.id} picking={picking} messages={lookup} onDone={() => void view.retry()} />}
      {chat.threadId && (
        <ChatApprovals
          threadId={chat.threadId}
          waiting={chat.waitingForOwner}
          onKeepGoing={() => void chat.submit(t('chat_keep_going'))}
          reviewedThrough={newest || undefined}
          streaming={chat.running}
          onRefreshThread={async () => {
            await loadMessages(chat.threadId as string)
            await view.retry()
          }}
        />
      )}
      {!picking.active && <TopicStarters items={starters} onSay={(text) => void chat.submit(text)} />}
      {!picking.active && (
        <ChatComposer
          ref={inputRef}
          id="hq-topic-composer"
          label={t('topic_chat_composer', { tag: topic.tag })}
          value={chat.draft.text}
          onChange={chat.draft.setText}
          onSend={(content) => void chat.submit(content)}
          onStop={chat.stop}
          running={chat.running}
          canQueue={outbox.enabled && !!chat.threadId}
          attachments={chat.draft.attachments}
          onAddFiles={chat.draft.addFiles}
          onRemoveAttachment={chat.draft.removeAttachment}
          onRetryAttachment={chat.draft.retryAttachment}
          connected={connected}
        />
      )}
      {fixing && view.detail && (
        <TopicFixSheet
          topic={view.detail.topic}
          onClose={() => setFixing(false)}
          onChanged={() => void view.retry()}
          onMovePick={() => picking.start()}
          onGone={(into) => (into ? onOpen(into) : onClose())}
        />
      )}
    </section>
  )
}
