import { useEffect, useRef, type ReactNode } from 'react'
import { ArrowLeft, X } from 'lucide-react'
import { t } from '~/strings'
import { showTopicChat } from '~/lib/chatsShown'
import { loadMessages } from '~/lib/threadApi'
import type { useSharedConnection } from '~/lib/connection'
import type { StreamMark } from '~/lib/streams'
import { ChatApprovals } from './ChatApprovals'
import { ChatBubble } from './ChatBubble'
import { ChatComposer } from './ChatComposer'
import { LiveTurnView } from './LiveTurnView'
import { quotedFor } from './MessageList'
import { newestSaved } from './useTopicsFeed'
import { useTopicChat, type WsSend } from './useTopicChat'
import type { useChatOutbox } from './useChatOutbox'

interface Props {
  stream: StreamMark
  connected: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: WsSend
  outbox: ReturnType<typeof useChatOutbox>
  onClose: () => void
  /** What the back arrow is called, where it does not lead to the main chat. */
  backLabel?: string
  /** Shown while the job runs in place of the reply being written. */
  live?: ReactNode
}

/** How near the end a reader must be for new words to pull the view along. */
const FOLLOW_PX = 160

/** One job's own chat beside the main one: what was asked, each step, its requests, and a box to add to it. */
export function StreamPane({ stream, connected, connState, send, outbox, onClose, backLabel, live: instead }: Props) {
  // The same sends a topic's chat makes: a chat beside the main one, whose id is already known.
  const chat = useTopicChat({ topicId: `stream:${stream.threadId}`, known: stream.threadId, connected, connState, send, outbox })
  const bodyRef = useRef<HTMLDivElement>(null)
  const liveRef = useRef<HTMLDivElement>(null)
  const following = useRef(true)
  const waiting = outbox.all.filter((e) => e.thread_id === stream.threadId)

  // HQ is told this chat is on screen, so what it says here is not news to the owner.
  useEffect(() => showTopicChat(stream.threadId), [stream.threadId])

  const toEnd = () => {
    const body = bodyRef.current
    if (body && following.current) body.scrollTop = body.scrollHeight
  }
  useEffect(toEnd, [chat.messages.length, waiting.length])
  // A streaming reply grows without redrawing this pane: watch its size instead.
  useEffect(() => {
    const live = liveRef.current
    if (!live || typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(toEnd)
    watch.observe(live)
    return () => watch.disconnect()
  }, [])

  return (
    <section className="hq-topic" aria-label={stream.title} data-stream-pane={stream.threadId}>
      <div className="a-pane-head hq-topic-head">
        <button type="button" className="a-ib sm hq-topic-back" aria-label={backLabel ?? t('topic_back_main')} onClick={onClose}>
          <ArrowLeft className="a-ic sm" aria-hidden="true" />
        </button>
        <div className="hq-topic-title">
          <b className="a-body-sm-b">{stream.title}</b>
          <span className="a-cap a-muted">{t('stream_head')}</span>
        </div>
        <button type="button" className="a-ib sm hq-topic-close" aria-label={t('close')} title={t('close')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      <div
        ref={bodyRef}
        className="hq-topic-body"
        onScroll={(e) => (following.current = FOLLOW_PX > e.currentTarget.scrollHeight - e.currentTarget.scrollTop - e.currentTarget.clientHeight)}
      >
        {chat.messages.map((m) => (
          <div key={m.messageId} className="hq-topic-mid">
            <ChatBubble
              quick={chat.quick?.messageId === m.messageId ? chat.quick.state : undefined}
              onQuickPick={chat.quick?.messageId === m.messageId ? chat.pickQuick : undefined}
              message={{ id: m.messageId, role: m.role, content: m.content, timestamp: m.createdAt, toolSteps: m.toolSteps, stepCredits: m.stepCredits, attachments: m.attachments, stopped: m.stopped, driver: m.driver, offRecord: m.offRecord, notice: m.notice, changedNotes: m.changedNotes, settingsCards: m.settingsCards, recordedVia: m.recordedVia, spoken: m.spoken, taint: m.taint, threadId: m.threadId }}
              quoted={quotedFor(chat.messages, m.replyTo)}
            />
          </div>
        ))}
        <div ref={liveRef}>
          {instead ?? <LiveTurnView threadId={stream.threadId} onStop={chat.stop} />}
        </div>
        {waiting.length > 0 && (
          <section className="hq-topic-wait" aria-label={t('topic_waiting_heading')}>
            <span className="a-grp">{t('topic_waiting_heading')}</span>
            {waiting.map((e) => (
              <p key={e.client_id} className="a-body-sm">
                {(e.payload as { content: string }).content}
              </p>
            ))}
          </section>
        )}
      </div>
      <ChatApprovals
        threadId={stream.threadId}
        waiting={chat.waitingForOwner}
        onKeepGoing={() => void chat.submit(t('chat_keep_going'))}
        reviewedThrough={newestSaved(chat.messages) || undefined}
        streaming={chat.running}
        onRefreshThread={() => loadMessages(stream.threadId)}
      />
      <ChatComposer
        id="hq-stream-composer"
        label={t('stream_composer')}
        value={chat.draft.text}
        onChange={chat.draft.setText}
        onSend={(content) => void chat.submit(content)}
        onStop={chat.stop}
        running={chat.running}
        canQueue={outbox.enabled}
        attachments={chat.draft.attachments}
        onAddFiles={chat.draft.addFiles}
        onRemoveAttachment={chat.draft.removeAttachment}
        onRetryAttachment={chat.draft.retryAttachment}
        connected={connected}
      />
    </section>
  )
}
