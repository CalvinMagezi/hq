import { forwardRef, useImperativeHandle, useMemo, useRef, useState } from 'react'
import { t } from '~/strings'
import { EyeOff, KeyRound, Plus, Send, Square, WifiOff, X } from 'lucide-react'
import { QuoteLine, type Quoted } from './ChatBubble'
import { isSlashInput } from './slashInput'
import { enterSendsMessage, readEnterSends, writeEnterSends } from '~/lib/enterRule'
import { tooBig } from '~/lib/chatUploads'
import { ComposerAttachments, type PendingAttachment } from './AttachmentChips'
import { TriggerMenu, useTriggerItems, type TriggerItem } from './TriggerMenu'
import { insertReference, referenceBefore, triggerAt } from '~/lib/triggers'
import { findSecret, withCardRequest } from '~/lib/secretGuard'
import { useOpening } from '~/lib/useOpening'
import { useGrowingBox } from '~/lib/useGrowingBox'

// The box grows with its text up to this height, then scrolls.
// Phones have no Shift key for a newline, so there Enter adds one and only the button sends.
const TOUCH_QUERY = '(pointer: coarse)'
interface Props {
  value: string
  onChange: (value: string) => void
  /** Sends the given text, or the current input when called with none. */
  onSend: (content?: string) => void
  onStop: () => void
  /** Up Arrow in an empty box takes the last message back to change. */
  onEditLast?: () => void
  /** Set while a sent message is being changed: Esc leaves the edit. */
  onCancelEdit?: () => void
  /** A reply is streaming, so the button stops it instead of sending. */
  running: boolean
  attachments: PendingAttachment[]
  onAddFiles: (files: File[]) => void
  onRemoveAttachment: (id: string) => void
  onRetryAttachment: (id: string) => void
  /** The socket is up; while it is down the draft is kept and sending waits. */
  connected: boolean
  /** With the socket down, a plain message can still be sent: it waits in the outbox. */
  canQueue?: boolean
  /** An edited message keeps its earlier files, so it can be sent with no new text or files. */
  hasKeptFiles?: boolean
  /** The message the next send answers, shown above the box with a way to cancel. */
  replyTo?: Quoted | null
  onCancelReply?: () => void
  /** The next send goes off the record. */
  offRecord?: boolean
  onToggleOffRecord?: () => void
  /** While the main chat replies: whether a send starts its own job (`new`) or joins the running one (`add`). */
  busy?: 'new' | 'add'
  onBusy?: (mode: 'new' | 'add') => void
  /** A second box on the same screen (a topic's chat) names itself and takes its own id. */
  id?: string
  label?: string
}

/** Message input with attachments, and the send/stop button. */
interface SendInputs {
  connected: boolean
  running: boolean
  canQueue: boolean
  /** No files attached or kept: only plain text can wait in the outbox. */
  plain: boolean
  /** A send now starts its own job, so it goes while a reply runs, files and all. */
  beside?: boolean
  /** A file is still uploading or too big. */
  blocked: boolean
  hasContent: boolean
}

/** Whether Send is live, and whether pressing it queues the message (HQ out of reach, or a reply still running). */
export function sendState({ connected, running, canQueue, plain, beside = false, blocked, hasContent }: SendInputs): { queueing: boolean; canSend: boolean } {
  if (beside && connected && running) return { queueing: false, canSend: !blocked && hasContent }
  const queueing = (!connected || running) && canQueue && plain
  return { queueing, canSend: (connected || queueing) && (!running || queueing) && !blocked && hasContent }
}

export const ChatComposer = forwardRef<HTMLTextAreaElement, Props>(function ChatComposer(
  { value, onChange, onSend, onStop, onEditLast, onCancelEdit, running, attachments, onAddFiles, onRemoveAttachment, onRetryAttachment, connected, canQueue = false, hasKeptFiles = false, replyTo, onCancelReply, offRecord = false, onToggleOffRecord, busy, onBusy, id = 'hq-composer', label },
  ref,
) {
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  const fileInputRef = useRef<HTMLInputElement>(null)
  const [enterSends, setEnterSends] = useState<boolean | null>(() => (typeof window === 'undefined' ? null : readEnterSends()))
  useImperativeHandle(ref, () => textareaRef.current as HTMLTextAreaElement)
  // "@" and "#" open a short list of things to point at; the caret says which word is being typed.
  const [caret, setCaret] = useState(0)
  const [chosen, setChosen] = useState(0)
  const [dismissed, setDismissed] = useState<string | null>(null)
  const found = isSlashInput(value) ? null : triggerAt(value, caret)
  const trigger = found && dismissed !== `${found.start}:${found.char}` ? found : null
  const triggerItems = useTriggerItems(trigger)
  const menuOpen = trigger !== null
  const at = Math.min(chosen, Math.max(triggerItems.length - 1, 0))

  const pickItem = (item: TriggerItem) => {
    if (!trigger) return
    const out = insertReference(value, trigger, caret, item.reference)
    onChange(out.text)
    setCaret(out.caret)
    requestAnimationFrame(() => textareaRef.current?.setSelectionRange(out.caret, out.caret))
  }

  useGrowingBox(textareaRef, value)

  const uploading = attachments.some((a) => a.status === 'uploading')
  const hasReady = attachments.some((a) => a.status === 'ready')
  // One reply runs at a time per chat. Plain text can still wait: behind a running reply it goes out
  // the moment that reply ends, and with the socket down it waits in the outbox.
  const hasBigFile = attachments.some((a) => tooBig(a.file))
  const hasContent = !!value.trim() || hasReady || hasKeptFiles
  const { canSend } = sendState({
    connected,
    running,
    canQueue,
    plain: attachments.length === 0 && !hasKeptFiles,
    beside: busy === 'new',
    blocked: uploading || hasBigFile,
    hasContent,
  })

  // Something shaped like a key in the draft holds the send until the person chooses what to do.
  const secret = useMemo(() => findSecret(value), [value])
  const [sendAnywayFor, setSendAnywayFor] = useState<string | null>(null)
  const guarded = secret !== null && sendAnywayFor !== value
  const guardedSend = () => {
    if (!guarded) onSend()
  }
  const askForCard = () => {
    if (!secret) return
    onChange(withCardRequest(value, t('secret_guard_removed'), t('secret_guard_card_request')))
  }

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (menuOpen) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        if (triggerItems.length > 0) {
          e.preventDefault()
          setChosen((i) => (e.key === 'ArrowDown' ? (i + 1) % triggerItems.length : (i - 1 + triggerItems.length) % triggerItems.length))
        }
        return
      }
      if ((e.key === 'Enter' || e.key === 'Tab') && !e.shiftKey && !e.nativeEvent.isComposing && triggerItems[at]) {
        e.preventDefault()
        pickItem(triggerItems[at])
        return
      }
      if (e.key === 'Escape' && trigger) {
        e.preventDefault()
        setDismissed(`${trigger.start}:${trigger.char}`)
        return
      }
    }
    // One Backspace takes a whole reference this box wrote, not a letter at a time.
    if (e.key === 'Backspace' && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const el = e.currentTarget
      const span = el.selectionStart === el.selectionEnd ? referenceBefore(value, el.selectionStart) : null
      if (span) {
        e.preventDefault()
        onChange(value.slice(0, span[0]) + value.slice(span[1]))
        setCaret(span[0])
        requestAnimationFrame(() => textareaRef.current?.setSelectionRange(span[0], span[0]))
        return
      }
    }
    if (e.key === 'Escape' && replyTo && onCancelReply) {
      e.preventDefault()
      onCancelReply()
      return
    }
    if (e.key === 'Escape' && onCancelEdit) {
      e.preventDefault()
      onCancelEdit()
      return
    }
    if (e.key === 'Escape' && running) {
      onStop()
      return
    }
    if (e.key === 'ArrowUp' && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && value === '' && onEditLast) {
      e.preventDefault()
      onEditLast()
      return
    }
    const send = enterSendsMessage({
      key: e.key,
      shiftKey: e.shiftKey,
      isComposing: e.nativeEvent.isComposing,
      keyCode: e.keyCode,
      coarse: window.matchMedia(TOUCH_QUERY).matches,
      enterSends,
    })
    if (!send) return
    e.preventDefault()
    if (canSend) guardedSend()
  }

  const onPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData.files)
    if (files.length === 0) return
    e.preventDefault()
    onAddFiles(files)
  }

  const opening = useOpening()
  const sendTitle = !connected ? t('chat_banner_reconnecting') : uploading ? t('chat_send_waiting_files') : t('chat_send')

  return (
    <div className="hq-comp">
      {menuOpen && trigger && <TriggerMenu items={triggerItems} active={at} query={trigger.query} onPick={pickItem} />}

      {!connected && !canQueue && !opening && (
        <p role="status" className="a-cap a-warn-t hq-comp-note">
          <WifiOff className="a-ic xs" aria-hidden="true" /> {t('outbox_shared_send')}
        </p>
      )}
      {hasBigFile && (
        <p role="status" className="a-cap a-warn-t hq-comp-note">
          {t('chat_remove_big')}
        </p>
      )}
      <ComposerAttachments items={attachments} onRemove={onRemoveAttachment} onRetry={onRetryAttachment} />
      {replyTo && (
        <div className="hq-comp-reply">
          <QuoteLine quoted={replyTo} />
          <button type="button" className="a-ib sm" onClick={onCancelReply} title={t('chat_reply_cancel')} aria-label={t('chat_reply_cancel')}>
            <X className="a-ic xs" aria-hidden="true" />
          </button>
        </div>
      )}
      {guarded && (
        <div role="alert" className="hq-comp-secret" data-testid="secret-guard">
          <p className="a-cap a-warn-t hq-comp-note">
            <KeyRound className="a-ic xs" aria-hidden="true" /> {t('secret_guard_warning')}
          </p>
          <span className="hq-comp-secret-acts">
            <button type="button" className="a-btn secondary compact" onClick={askForCard}>
              {t('secret_guard_use_card')}
            </button>
            <button type="button" className="a-btn secondary compact" onClick={() => textareaRef.current?.focus()}>
              {t('secret_guard_edit')}
            </button>
            <button type="button" className="a-link" onClick={() => setSendAnywayFor(value)}>
              {t('secret_guard_send_anyway')}
            </button>
          </span>
        </div>
      )}
      {offRecord && (
        <p role="status" className="a-cap hq-comp-note hq-off-record-note">
          <EyeOff className="a-ic xs" aria-hidden="true" /> {t('chat_off_record_on')}
        </p>
      )}

      {busy && onBusy && hasContent && (
        <p className="a-cap a-muted hq-comp-note" data-testid="busy-mode">
          {t(busy === 'new' ? 'stream_beside_note' : 'stream_add_note')}{' '}
          <button type="button" className="a-link" onClick={() => onBusy(busy === 'new' ? 'add' : 'new')}>
            {t(busy === 'new' ? 'stream_beside_add' : 'stream_add_new')}
          </button>
        </p>
      )}

      <div className="a-comp" data-off-record={offRecord || undefined}>
      <div className="a-comp-in">
        <input
          ref={fileInputRef}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            const files = Array.from(e.target.files ?? [])
            // Clearing lets the same file be picked again after it was removed.
            e.target.value = ''
            if (files.length > 0) onAddFiles(files)
          }}
        />
        <button type="button" className="a-ib" onClick={() => fileInputRef.current?.click()} aria-label={t('chat_attach')}>
          <Plus className="a-ic" aria-hidden="true" />
        </button>
        {onToggleOffRecord && (
          <button
            type="button"
            className={`a-ib${offRecord ? ' on' : ''}`}
            onClick={onToggleOffRecord}
            aria-pressed={offRecord}
            title={offRecord ? t('chat_off_record_on') : t('chat_off_record_off')}
            aria-label={t('chat_off_record_off')}
          >
            <EyeOff className="a-ic" aria-hidden="true" />
          </button>
        )}
        <div className="a-comp-field">
          <label className="a-sr" htmlFor={id}>
            {label ?? t('chat_message_hq')}
          </label>
          <textarea
            id={id}
            ref={textareaRef}
            value={value}
            onChange={(e) => {
              onChange(e.target.value)
              setCaret(e.target.selectionStart)
              setChosen(0)
            }}
            onKeyUp={(e) => setCaret(e.currentTarget.selectionStart)}
            onClick={(e) => setCaret(e.currentTarget.selectionStart)}
            aria-haspopup="listbox"
            aria-activedescendant={menuOpen && triggerItems.length > 0 ? `hq-trig-${at}` : undefined}
            onKeyDown={onKeyDown}
            onPaste={onPaste}
            placeholder={label ?? t('chat_message_hq')}
            rows={1}
            enterKeyHint="enter"
          />
        </div>
        {running ? (
          <>
            {canSend && (
              <button type="button" className="a-send" onClick={guardedSend} title={t(busy === 'new' ? 'stream_start' : 'chat_send_next')} aria-label={t(busy === 'new' ? 'stream_start' : 'chat_send_next')}>
                <Send className="a-ic sm" aria-hidden="true" />
              </button>
            )}
            <button type="button" className="a-send stop" onClick={onStop} aria-label={t('chat_stop')}>
              <Square className="a-ic sm solid" aria-hidden="true" />
            </button>
          </>
        ) : (
          <button type="button" className="a-send" onClick={guardedSend} disabled={!canSend} title={sendTitle} aria-label={t('chat_send')}>
            <Send className="a-ic sm" aria-hidden="true" />
          </button>
        )}
      </div>
      </div>
      <p className="a-cap a-muted hq-comp-enter">
        {t(enterSends ?? true ? 'chat_hint_sends' : 'chat_hint_newline')}
        <button
          type="button"
          className="a-link"
          title={t('chat_enter_sends_hint')}
          onClick={() => {
            const next = !(enterSends ?? true)
            writeEnterSends(next)
            setEnterSends(next)
          }}
        >
          {t('chat_hint_change')}
        </button>
      </p>
    </div>
  )
})
