import { peekOnClick } from '~/lib/peek'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'
import { Mic, Copy, Check, Eraser, EyeOff, FilePlus, GitBranch, ListChecks, Pencil, Plug, Reply, RotateCw, Star, Terminal } from 'lucide-react'
import type { ToolStep } from '~/store/threadStore'
import type { DriverMeta } from '~/lib/sessionsApi'
import type { ChatAttachment } from '~/lib/chatUploads'
import { deliverablesFirst, type ReplyFile } from '~/lib/replyFiles'
import { CREDITS_TOOLTIP, formatCredits, totalCredits, type StepCredit } from '~/lib/stepCredits'
import { ToolCallBlock } from './ToolCallBlock'
import { LiveLine } from './LiveLine'
import { FileCard, MadeCard } from './ReplyExtras'
import { MessageSheet } from './MessageSheet'
import { useTopicsUi } from './TopicsContext'
import { mergeHandlers, useLongPress } from './useLongPress'
import { hasWhatUsed } from '~/lib/whatUsed'
import { RememberedChip } from './RememberedChip'
import { madeNotes, type MadeNote } from '~/lib/replySources'
import { ThinkingPanel } from './ThinkingPanel'
import { AdvisorPanel } from './AdvisorPanel'
import type { AdviceRecord, PendingAdvice } from '~/lib/advice'
import { IdText } from './IdChip'
import { FromChips } from './FromChips'
import { OpenTopicButton, TopicCards } from './TopicCards'
import { ChangedNotes } from './ChangedNotes'
import { SavedMemories } from './SavedMemories'
import type { ChangedNotes as ChangedNotesMeta } from '~/lib/turnUndo'
import type { TopicRef } from '~/lib/topicRef'
import type { TopicCard } from '~/lib/topicCards'
import { shortId } from '~/lib/idChips'
import type { NoticeMeta } from '~/lib/workStamp'
import { MessageAttachments } from './AttachmentChips'
import { t, type StringKey } from '~/strings'
import type { RecordedVia } from '~/lib/threadApi'
import { MarkdownViewer } from '../MarkdownViewer'
import { Linked } from './Linked'
import { useSwipeToReply } from './useSwipeToReply'
import { QuickReplies } from './QuickReplies'
import type { QuickState } from '~/lib/quickReplies'
import { SettingsCard } from './SettingsCard'
import { ReviewedSafeButton } from './ReviewedSafeButton'
import { clockTime } from '~/lib/time'

const COPIED_FLASH_MS = 1500

interface DisplayMessage {
  id: string
  role: 'user' | 'assistant'
  content: string
  timestamp: number
  toolSteps?: ToolStep[]
  stepCredits?: StepCredit[]
  /** Second opinions this reply asked for. */
  advice?: AdviceRecord[]
  /** Live only: second opinions still being asked for. */
  advisorsPending?: PendingAdvice[]
  reasoning?: string
  attachments?: ChatAttachment[]
  stopped?: boolean
  driver?: DriverMeta
  /** The MCP client that asked this question, when it did not come from this chat's composer. */
  viaMcp?: string
  /** Written on the phone, desktop, Telegram, Discord or the terminal rather than the web app. */
  recordedVia?: RecordedVia
  /** Asked by voice. */
  spoken?: boolean
  /** Files this reply made, checked by the server. */
  files?: ReplyFile[]
  /** The notes HQ remembered and showed the model for this reply. */
  recalled?: number[]
  /** Starred by the owner. */
  starred?: boolean
  /** Sent off the record, or HQ's answer to such a message. */
  offRecord?: boolean
  /** An owner-facing line: drawn as one quiet line, with no footers or actions. */
  notice?: NoticeMeta
  /** Topics this reply drew on. */
  fromTopics?: TopicRef[]
  /** What it passed to topics, or offers to. */
  topicCards?: (TopicCard | null)[]
  /** The topic this line reports on. */
  reportsOn?: TopicRef
  /** The notes HQ changed while answering, with the one Undo. */
  changedNotes?: ChangedNotesMeta
  /** The owner's message this reply answered, which the "HQ saved" line asks about. */
  turn?: string
  /** Settings cards this reply shows, by id. */
  settingsCards?: string[]
  /** Outside-text source that tainted this reply (`meta.taint`), when non-null. */
  taint?: string
  /** Chat thread id, for the reviewed-safe action. */
  threadId?: string
}

/** The message a reply answers, as its bubble quotes it. `null` text: it is no longer loaded here. */
export interface Quoted {
  role: 'user' | 'assistant'
  text: string | null
}

interface Props {
  message: DisplayMessage
  /** Still streaming: panels show progress and the footer waits for the end. */
  live?: boolean
  /** Offered on the user's own saved messages. */
  onEdit?: () => void
  /** Offered on the last reply. */
  onRegenerate?: () => void
  /** Offered on HQ's saved replies: keep this one as a note in the Vault. */
  onSave?: () => void
  /** Offered on HQ's saved replies: start a task from this one. */
  onMakeTask?: () => void
  /** Offered on saved messages that may hold a secret: cut it out of every stored copy. */
  onScrub?: () => void
  /** Starts picking messages to fold into a topic, with this one picked. Absent when topics are off. */
  onFold?: () => void
  /** Live only: when the turn started, for the seconds on the live line. */
  startedAt?: number
  /** Live only: the live line offers it after ten seconds. */
  onStop?: () => void
  /** A source chip was pressed. */
  /** Opens what this reply used: the notes it read, its sources, its steps and cost. */
  onOpenUsed?: () => void
  /** A made note's Open was pressed. */
  onOpenMade?: (note: MadeNote) => void
  /** Helpers still working in real state. */
  runningHelpers?: number
  /** The message this one answers, quoted above it. */
  quoted?: Quoted
  /** Offered on saved messages: reply to this one (also a swipe to the right on a touch screen). */
  onReply?: () => void
  /** Offered on saved messages: star or unstar. */
  onStar?: () => void
  /** A question card's buttons, or the answer that was given. A tap sends that text as the reply to this card. */
  quick?: QuickState
  onQuickPick?: (text: string) => void
  /** Something else: the composer opens on this card. */
  onQuickOther?: () => void
  /** Offered only on the latest HQ reply whose meta.taint is non-null. */
  showReviewedButton?: boolean
  /** Newest saved message id rendered on screen, sent as `through` when the owner taps ReviewedSafeButton. */
  reviewedThrough?: string
}

/**
 * One chat message. A streaming reply renders through this same layout
 * (thinking, tools, then text), so nothing moves when it becomes a saved message.
 */
export function ChatBubble({ message, live = false, startedAt, onEdit, onRegenerate, onSave, onMakeTask, onScrub, onFold, onStop, onOpenUsed, onOpenMade, runningHelpers, quoted, onReply, onStar, quick, onQuickPick, onQuickOther, showReviewedButton = false, reviewedThrough }: Props) {
  const [copied, setCopied] = useState(false)
  const [sheet, setSheet] = useState(false)
  // With topics on, each bubble says when it was said, so the "scrolled back" label can read the date at the top.
  const topicsOn = useTopicsUi().enabled
  // A touch screen has no hover: a held message opens its sheet, and swiping it to the right still replies.
  const swipe = mergeHandlers(useSwipeToReply(live ? undefined : onReply), useLongPress(live ? undefined : () => setSheet(true)))
  const isUser = message.role === 'user'
  const usedOpen = !isUser && !live && hasWhatUsed(message.toolSteps) ? onOpenUsed : undefined
  const steps = message.toolSteps ?? []
  const replyCredits = isUser ? null : totalCredits(message.stepCredits)
  // What the reply read and made is only known once it is saved; while it streams, the live line speaks.
  const made = !isUser && !live ? madeNotes(steps) : []

  const handleCopy = () => {
    void navigator.clipboard.writeText(message.content)
    setCopied(true)
    setTimeout(() => setCopied(false), COPIED_FLASH_MS)
  }

  // A notice is said once and left alone: no time, credits, steps or buttons under it.
  if (message.notice && !live && !isUser) {
    return (
      <p className="a-cap a-muted hq-notice hq-msg" role="status">
        <IdText text={message.content} />
      </p>
    )
  }

  return (
    <div className={`${isUser ? 'a-u' : 'a-a'} hq-msg${message.offRecord ? ' hq-off-record' : ''}`} {...swipe} {...(topicsOn ? { 'data-at': message.timestamp } : {})}>
      {message.offRecord && (
        <span className="a-cap a-muted hq-msg-label">
          <EyeOff className="a-ic xs" aria-hidden="true" /> {t('chat_off_record_label')}
        </span>
      )}
      {quoted && <QuoteLine quoted={quoted} />}
      {isUser && message.viaMcp && <McpLabel caller={message.viaMcp} />}
      {isUser && !message.viaMcp && message.recordedVia && <ViaLabel via={message.recordedVia} />}
      {isUser && message.spoken && (
        <span className="a-cap a-muted hq-msg-label">
          <Mic className="a-ic xs" aria-hidden="true" /> {t('chat_spoken')}
        </span>
      )}
      {!isUser && message.driver && <DriverLabel driver={message.driver} />}
      {!isUser && message.reasoning && <ThinkingPanel content={message.reasoning} live={live} />}
      {!isUser && live && <LiveLine steps={steps} startedAt={startedAt} writing={message.content !== ''} thinking={!!message.reasoning} runningHelpers={runningHelpers} onStop={onStop} />}
      {!isUser && <AdvisorPanel pending={message.advisorsPending} advice={message.advice} />}
      {message.attachments && <MessageAttachments attachments={message.attachments} />}

      {message.content && (
        isUser
          ? <p className="hq-msg-text"><Linked text={message.content} /></p>
          : <MarkdownViewer content={message.content} bare live={live} onOpenFile={(path) => onOpenMade?.({ title: path.split('/').pop() ?? path, path })} />
      )}
      {!isUser && !live && steps.length > 0 && <ToolCallBlock steps={steps} credits={message.stepCredits} onOpenUsed={usedOpen} />}
      {!isUser && !live && deliverablesFirst(message.files ?? []).map((f) => (
        <FileCard key={f.path} file={f} onOpenNote={(note) => onOpenMade?.(note)} />
      ))}
      {made.map((n) => (
        <MadeCard key={n.path} note={n} onOpen={(note) => onOpenMade?.(note)} />
      ))}
      {!isUser && !live && message.topicCards && <TopicCards messageId={message.id} cards={message.topicCards} />}
      {!isUser && !live && message.reportsOn && <OpenTopicButton topic={message.reportsOn} />}
      {!isUser && !live && message.fromTopics && <FromChips topics={message.fromTopics} />}
      {!isUser && !live && message.recalled && <RememberedChip ids={message.recalled} />}
      {!isUser && !live && message.changedNotes && <ChangedNotes changed={message.changedNotes} />}
      {!isUser && !live && message.turn && <SavedMemories turn={message.turn} at={message.timestamp} />}
      {!isUser && !live && message.settingsCards?.map((id) => <SettingsCard key={id} id={id} />)}
      {!isUser && !live && quick && onQuickPick && onQuickOther && <QuickReplies state={quick} onPick={onQuickPick} onOther={onQuickOther} />}

      {!live && (
        <div className="a-meta">
          <span>
            {clockTime(message.timestamp)}
            {message.stopped && <span className="a-warn-t hq-meta-gap">{t('chat_stopped')}</span>}
            {replyCredits !== null && (
              <span className="hq-meta-gap" title={CREDITS_TOOLTIP}>
                {formatCredits(replyCredits)}
              </span>
            )}
          </span>
          <span className="hq-msg-actions">
            {onReply && (
              <button type="button" onClick={onReply} className="a-ib sm" title={t('chat_reply')} aria-label={t('chat_reply')}>
                <Reply className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {onStar && (
              <button
                type="button"
                onClick={onStar}
                className="a-ib sm"
                title={message.starred ? t('chat_unstar') : t('chat_star')}
                aria-label={message.starred ? t('chat_unstar') : t('chat_star')}
                aria-pressed={!!message.starred}
              >
                <Star className={`a-ic xs${message.starred ? ' hq-starred' : ''}`} aria-hidden="true" />
              </button>
            )}
            {onEdit && (
              <button type="button" onClick={onEdit} className="a-ib sm" title={t('chat_edit_resend')} aria-label={t('chat_edit_resend')}>
                <Pencil className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {onRegenerate && (
              <button type="button" onClick={onRegenerate} className="a-ib sm" title={t('chat_regenerate')} aria-label={t('chat_regenerate')}>
                <RotateCw className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {message.content && (
              <button type="button" onClick={handleCopy} className="a-ib sm" title={copied ? t('chat_copied') : t('chat_copy')} aria-label={t('chat_copy')}>
                {copied ? <Check className="a-ic xs a-ok-t" aria-hidden="true" /> : <Copy className="a-ic xs" aria-hidden="true" />}
              </button>
            )}
            {onSave && message.content && (
              <button type="button" onClick={onSave} className="a-ib sm" title={t('chat_save_vault')} aria-label={t('chat_save_vault')}>
                <FilePlus className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {onMakeTask && message.content && (
              <button type="button" onClick={onMakeTask} className="a-ib sm" title={t('chat_make_task')} aria-label={t('chat_make_task')}>
                <ListChecks className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {onScrub && message.content && (
              <button type="button" onClick={onScrub} className="a-ib sm" title={t('secret_scrub_action')} aria-label={t('secret_scrub_action')}>
                <Eraser className="a-ic xs" aria-hidden="true" />
              </button>
            )}
            {onFold && (
              <button type="button" onClick={onFold} className="a-ib sm" title={t('topic_fold_action')} aria-label={t('topic_fold_action')}>
                <GitBranch className="a-ic xs" aria-hidden="true" />
              </button>
            )}
          </span>
        </div>
      )}
      {!live && showReviewedButton && message.taint && message.threadId && (reviewedThrough || (!message.id.startsWith('local-') && !message.id.startsWith('streamed-'))) && (
        <div className="pt-1">
          <ReviewedSafeButton
            threadId={message.threadId}
            through={reviewedThrough || message.id}
            streaming={live}
          />
        </div>
      )}
      {sheet && (
        <MessageSheet
          starred={!!message.starred}
          onClose={() => setSheet(false)}
          onReply={onReply}
          onStar={onStar}
          onCopy={handleCopy}
          copied={copied}
          onSave={message.content ? onSave : undefined}
          onMakeTask={message.content ? onMakeTask : undefined}
          onScrub={message.content ? onScrub : undefined}
          onUsed={usedOpen}
          onFold={onFold}
        />
      )}
    </div>
  )
}

/** Most characters of a quoted message shown above a reply. */
const QUOTE_CHARS = 140

/** The message a reply answers, in one short line. */
export function QuoteLine({ quoted }: { quoted: Quoted }) {
  const who = quoted.role === 'user' ? t('chat_reply_you') : t('chat_reply_hq')
  const flat = quoted.text?.replace(/\s+/g, ' ').trim() ?? ''
  const text = quoted.text === null ? t('chat_quote_missing') : flat.length > QUOTE_CHARS ? `${flat.slice(0, QUOTE_CHARS)}...` : flat
  return (
    <div className="hq-quote">
      <span className="a-cap a-muted">{t('chat_replying_to', { who })}</span>
      <span className="a-cap hq-quote-text">{text}</span>
    </div>
  )
}

/** Marks a question an outside MCP client asked HQ, so it is not mistaken for something typed here. */
function McpLabel({ caller }: { caller: string }) {
  return (
    <div className="a-cap a-muted hq-msg-label" title={t('chat_via_mcp_title')}>
      <Plug className="a-ic xs" aria-hidden="true" />
      <span>{t('chat_via_mcp', { caller })}</span>
    </div>
  )
}

const VIA_LINES: Record<RecordedVia, StringKey> = {
  android: 'chat_recorded_via_android',
  desktop: 'chat_recorded_via_desktop',
  telegram: 'chat_recorded_via_telegram',
  discord: 'chat_recorded_via_discord',
  cli: 'chat_recorded_via_cli',
}

/** Where a message in the one chat was written, when that was not this web app. */
function ViaLabel({ via }: { via: RecordedVia }) {
  return <div className="a-cap a-muted hq-msg-label">{t(VIA_LINES[via])}</div>
}

/** Marks a message HQ posted for a watched session rather than in answer to the user. */
function DriverLabel({ driver }: { driver: DriverMeta }) {
  const drove = driver.mode === 'drive'
  return (
    <div className="a-cap a-muted hq-msg-label" title={drove ? t('chat_helper_acted') : t('chat_helper_update')}>
      <Terminal className="a-ic xs" aria-hidden="true" />
      <span>
        {t('chat_helper_label', { id: shortId(driver.sessionId).short.replace(/^helper /, '') })}
        {driver.reason && ` · ${driver.reason}`}
      </span>
      {drove && <span className="a-warn-t">{t('chat_acted_for_you')}</span>}
      {!drove && (
        <Link to="/helpers/$id" params={{ id: driver.sessionId }} className="a-link" onClick={peekOnClick({ kind: 'helper', id: driver.sessionId })}>
          {t('chat_answer_in_helpers')}
        </Link>
      )}
    </div>
  )
}
