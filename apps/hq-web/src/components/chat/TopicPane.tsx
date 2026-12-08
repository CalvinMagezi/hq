import { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowLeft, GitBranch, Loader2, Send, Settings2, X } from 'lucide-react'
import { t, tn } from '~/strings'
import type { ThreadMessage } from '~/store/threadStore'
import { feedMessages, feedRows, pendingTail } from '~/lib/topicsFeed'
import { WorkRow } from './WorkRow'
import { ChatBubble } from './ChatBubble'
import { IdText } from './IdChip'
import { quotedFor } from './MessageList'
import { sessionWorkInfo } from '~/lib/workRows'
import type { WatchedSession } from '~/lib/sessionsApi'
import type { TopicRef } from '~/lib/topicsApi'
import { pickable } from '~/lib/topicPick'
import type { OpenedTopic } from './useTopicsChat'
import { MoveBar, PickRow } from './FoldPicker'
import { runAction } from '~/lib/topicActions'
import { topicsApi } from '~/lib/topicsApi'
import { TopicFixSheet } from './TopicFixSheet'
import { TopicNotesSection } from '../vault/TopicNotesSection'
import { usePicking } from './usePicking'
import { useTopicView } from './useTopicView'
import { useTopicSend, type WsSend } from './useTopicSend'
import type { useChatOutbox } from './useChatOutbox'
import type { useSharedConnection } from '~/lib/connection'

interface Props {
  opened: OpenedTopic
  mainThreadId: string | null
  /** Messages of the main chat in the store: the pending ones sent from here show in this pane too. */
  stored: ThreadMessage[]
  sessions: WatchedSession[]
  connected: boolean
  replying: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: WsSend
  outbox: ReturnType<typeof useChatOutbox>
  latestSaved: string
  onClose: () => void
  /** Opens another topic here (after a merge). */
  onOpen: (topic: TopicRef) => void
}

const messageId = (id: string) => ({ 'data-mid': id })

/**
 * One topic beside the chat: where it stands, its own messages across every stretch, and a box that files what is
 * written there under the topic. It is a view over the one chat: nothing is copied, and edit and regenerate are off here.
 */
export function TopicPane({ opened, mainThreadId, stored, sessions, connected, replying, connState, send, outbox, latestSaved, onClose, onOpen }: Props) {
  const { topic } = opened
  const view = useTopicView(topic.id, opened.messageId, latestSaved)
  const sendBox = useTopicSend({ mainThreadId, topicId: topic.id, connected, replying, connState, send, outbox })
  const bodyRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const placed = useRef(false)
  const picking = usePicking()
  const [fixing, setFixing] = useState(false)

  const mineStored = useMemo(() => stored.filter((m) => sendBox.mine.current.has(m.messageId)), [stored, sendBox.mine])
  const tail = useMemo(() => pendingTail(view.feed.items, mineStored), [view.feed.items, mineStored])
  const rows = useMemo(() => feedRows(view.feed.items, tail), [view.feed.items, tail])
  const lookup = useMemo(() => [...feedMessages(view.feed.items), ...tail], [view.feed.items, tail])
  const count = view.detail?.topic.messageCount ?? lookup.length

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
    // New words at the end follow the reader only when they were already at the end.
    if (body.scrollHeight - body.scrollTop - body.clientHeight < 120) body.scrollTop = body.scrollHeight
  }, [view.load.status, rows.length, opened.messageId, opened.focus])
  useEffect(() => {
    placed.current = false
  }, [topic.id, opened.messageId])

  const d = view.detail
  const chips = [
    d && d.pullRequests.length > 0 ? tn('topic_chip_prs', d.pullRequests.length) : null,
    d && d.tasks.length > 0 ? tn('topic_chip_tasks', d.tasks.length) : null,
    d && d.sessions.length > 0 ? tn('topic_chip_helpers', d.sessions.length) : null,
  ].filter((c): c is string => c !== null)

  return (
    <section className="hq-topic" aria-label={topic.name} data-topic-pane={topic.id}>
      <div className="a-pane-head hq-topic-head">
        <button type="button" className="a-ib sm hq-topic-back" aria-label={t('topic_back_main')} onClick={onClose}>
          <ArrowLeft className="a-ic sm" aria-hidden="true" />
        </button>
        <GitBranch className="a-ic sm hq-topic-icon" aria-hidden="true" />
        <div className="hq-topic-title">
          <b className="a-body-sm-b">{topic.name}</b>
          <span className="a-cap a-muted">{tn('topic_head_meta', count)}</span>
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
        <button type="button" className="a-btn secondary compact hq-topic-return" onClick={onClose}>
          {t('topic_return_main')}
        </button>
        <button type="button" className="a-ib sm" aria-label={t('close')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>

      <div ref={bodyRef} className="hq-topic-body">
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
            {d?.summary && (
              <div className="hq-topic-stands">
                <span className="a-grp">{t('topic_where_it_stands')}</span>
                <p className="a-body-sm">{d.summary}</p>
              </div>
            )}
            {d?.notes && (
              <details className="hq-topic-notes">
                <summary className="a-body-sm-b">
                  {t('topic_notes_and_folders')}
                  <em className="a-count">{d.notes.total + d.folders.length}</em>
                </summary>
                <TopicNotesSection detail={d} onChanged={() => void view.retry()} />
              </details>
            )}
            <span className="a-cap a-muted">{t('topic_edit_off')}</span>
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
              if (row.kind !== 'message') return null
              const m = row.message
              return (
                <div key={m.messageId} className="hq-topic-mid" {...messageId(m.messageId)}>
                  <PickRow id={m.messageId} picking={picking} pickable={pickable(m)}>
                  <ChatBubble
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
            {sendBox.waiting.length > 0 && (
              <section className="hq-topic-wait" aria-label={t('topic_waiting_heading')}>
                <span className="a-grp">{t('topic_waiting_heading')}</span>
                {sendBox.waiting.map((e) => (
                  <p key={e.client_id} className="a-body-sm">
                    <IdText text={(e.payload as { content: string }).content} />
                  </p>
                ))}
              </section>
            )}
          </>
        )}
      </div>

      {sendBox.queueNote && (
        <p className="a-cap a-muted hq-topic-note" role="status">
          {t('topic_queue_note')}
        </p>
      )}
      {picking.active && <MoveBar topicId={topic.id} picking={picking} messages={lookup} onDone={() => void view.retry()} />}
      <div className="hq-comp" hidden={picking.active}>
        <div className="a-comp">
          <div className="a-comp-in">
            <div className="a-comp-field">
              <label className="a-sr" htmlFor="hq-topic-composer">
                {t('topic_composer_label', { name: topic.name })}
              </label>
              <textarea
                id="hq-topic-composer"
                ref={inputRef}
                value={sendBox.text}
                rows={1}
                placeholder={t('topic_composer_label', { name: topic.name })}
                onChange={(e) => sendBox.setText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing && !window.matchMedia('(pointer:coarse)').matches) {
                    e.preventDefault()
                    void sendBox.submit()
                  }
                }}
              />
            </div>
            <button type="button" className="a-send" disabled={sendBox.text.trim() === ''} aria-label={t('chat_send')} onClick={() => void sendBox.submit()}>
              <Send className="a-ic sm" aria-hidden="true" />
            </button>
          </div>
        </div>
      </div>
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
