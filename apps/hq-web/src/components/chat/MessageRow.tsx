import { memo } from 'react'
import { StreamCard, StreamFrom } from './StreamCard'
import { Zap } from 'lucide-react'
import { t } from '~/strings'
import type { ThreadMessage } from '~/store/threadStore'
import type { MadeNote } from '~/lib/replySources'
import type { QuickState } from '~/lib/quickReplies'
import { ChatBubble, type Quoted } from './ChatBubble'
import { StreamErrorBoundary } from './StreamErrorBoundary'
import { PickRow } from './FoldPicker'
import type { Picking } from './usePicking'

/**
 * What a row can do. One object whose members never change identity (they read the page's latest
 * handlers when called), so a row is redrawn only when its own message or its own flags change, not when
 * the page around it does (every keystroke in the box redraws the page).
 */
export interface RowActs {
  edit: (m: ThreadMessage) => void
  regenerate: () => void
  save: (m: ThreadMessage) => void
  makeTask: (m: ThreadMessage) => void
  scrub: (m: ThreadMessage) => void
  openUsed: (m: ThreadMessage) => void
  openMade: (note: MadeNote) => void
  reply: (m: ThreadMessage) => void
  star: (m: ThreadMessage) => void
  quickPick: (card: ThreadMessage, text: string) => void
  quickOther: (card: ThreadMessage) => void
  fold: (id: string) => void
  /** Send now on a message HQ holds for its next step. */
  sendNow: () => void
}

export interface RowProps {
  m: ThreadMessage
  quoted: Quoted | undefined
  quick: QuickState
  picking: Picking
  pickable: boolean
  /** Which actions this message is offered, decided by the list from the message and the chat's state. */
  can: {
    edit: boolean
    regenerate: boolean
    save: boolean
    makeTask: boolean
    scrub: boolean
    reply: boolean
    star: boolean
    openUsed: boolean
    openMade: boolean
    quick: boolean
    quickOther: boolean
    fold: boolean
    markReviewed?: boolean
  }
  acts: RowActs
  reviewedThrough?: string
}

const sameQuoted = (a: Quoted | undefined, b: Quoted | undefined) => a === b || (!!a && !!b && a.role === b.role && a.text === b.text)

const sameWords = (a: string[], b: string[]) => a.length === b.length && a.every((o, i) => o === b[i])

function sameQuick(a: QuickState, b: QuickState): boolean {
  if (a === b) return true
  if (!a || !b || a.kind !== b.kind) return false
  if (a.kind === 'answered' && b.kind === 'answered') return a.text === b.text
  return a.kind === 'open' && b.kind === 'open' && a.next === b.next && sameWords(a.options, b.options) && sameWords(a.done ?? [], b.done ?? [])
}

function sameCan(a: RowProps['can'], b: RowProps['can']): boolean {
  return (Object.keys(a) as (keyof RowProps['can'])[]).every((k) => a[k] === b[k])
}

function same(a: RowProps, b: RowProps): boolean {
  return a.m === b.m && a.picking === b.picking && a.pickable === b.pickable && a.acts === b.acts && a.reviewedThrough === b.reviewedThrough && sameQuoted(a.quoted, b.quoted) && sameQuick(a.quick, b.quick) && sameCan(a.can, b.can)
}

/** One saved message of the chat, with its error guard and its picking row. */
export const MessageRow = memo(function MessageRow({ m, quoted, quick, picking, pickable, can, acts, reviewedThrough }: RowProps) {
  return (
    <StreamErrorBoundary plainText={m.content} resetKey={m.content}>
      <PickRow id={m.messageId} picking={picking} pickable={pickable}>
        {m.stream && m.role === 'assistant' && !m.stream.started && <StreamFrom mark={m.stream} />}
        <ChatBubble
          message={{
            id: m.messageId,
            role: m.role,
            content: m.content,
            timestamp: m.createdAt,
            toolSteps: m.toolSteps,
            stepCredits: m.stepCredits,
            advice: m.advice,
            reasoning: m.reasoning,
            attachments: m.attachments,
            stopped: m.stopped,
            driver: m.driver,
            viaMcp: m.viaMcp,
            recordedVia: m.recordedVia,
            spoken: m.spoken,
            recalled: m.recalled,
            starred: m.starred,
            offRecord: m.offRecord,
            notice: m.notice,
            fromTopics: m.fromTopics,
            topicCards: m.topicCards,
            reportsOn: m.reportsOn,
            changedNotes: m.changedNotes,
            settingsCards: m.settingsCards,
            taint: m.taint,
            threadId: m.threadId,
          }}
          showReviewedButton={!!can.markReviewed}
          reviewedThrough={reviewedThrough}
          quoted={quoted}
          quick={quick}
          onQuickPick={can.quick ? (text) => acts.quickPick(m, text) : undefined}
          onQuickOther={can.quickOther ? () => acts.quickOther(m) : undefined}
          onReply={can.reply ? () => acts.reply(m) : undefined}
          onStar={can.star ? () => acts.star(m) : undefined}
          onOpenUsed={can.openUsed ? () => acts.openUsed(m) : undefined}
          onOpenMade={can.openMade ? acts.openMade : undefined}
          onEdit={can.edit ? () => acts.edit(m) : undefined}
          onRegenerate={can.regenerate ? acts.regenerate : undefined}
          onSave={can.save ? () => acts.save(m) : undefined}
          onMakeTask={can.makeTask ? () => acts.makeTask(m) : undefined}
          onScrub={can.scrub ? () => acts.scrub(m) : undefined}
          onFold={can.fold ? () => acts.fold(m.messageId) : undefined}
        />
        {m.stream && (m.role === 'user' || m.stream.started) && <StreamCard mark={m.stream} />}
        {m.steering && (
          <p className="hq-steer-line" role="status">
            {t(m.steering === 'waiting' ? 'chat_steer_waiting' : 'chat_steer_used')}
            {m.steering === 'waiting' && (
              <button type="button" className="a-btn quiet compact hq-steer-now" onClick={acts.sendNow} title={t('chat_steer_send_now_hint')}>
                <Zap className="a-ic xs" aria-hidden="true" />
                {t('chat_steer_send_now')}
              </button>
            )}
          </p>
        )}
      </PickRow>
    </StreamErrorBoundary>
  )
}, same)
