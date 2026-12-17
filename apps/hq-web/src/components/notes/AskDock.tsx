import { useState, type CSSProperties, type FormEvent } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { Send, X } from 'lucide-react'
import { useWS } from '~/context/WebSocketContext'
import { askFromNote, askState, cardLines, useNoteAsks, type AskState } from '~/lib/askFromNote'
import { toastAlert } from '~/lib/toast'
import { useThreadStore } from '~/store/threadStore'
import { t } from '~/strings'

export const ASK_FIELD_ID = 'hq-note-ask'

/** Puts the cursor in the note's Ask HQ field: the chip in the note's action row leads here instead of leaving the note. */
export function focusAsk(): void {
  const field = document.getElementById(ASK_FIELD_ID)
  field?.scrollIntoView({ block: 'nearest' })
  field?.focus()
}

interface ReplyProps {
  words: string
  state: AskState
  /** HQ stopped to wait for the person's OK. */
  needsOk: boolean
  onOpenChat: () => void
  onClose: () => void
}

/** The card HQ's answer comes back as: what was asked, the first lines of the reply, and the way into the chat. */
export function AskReply({ words, state, needsOk, onOpenChat, onClose }: ReplyProps) {
  const card = cardLines(state.reply)
  const shown = card.lines.filter((line) => line !== '')
  return (
    <section className="a-card hq-ask-reply" aria-label={t('note_reply_title')} aria-live="polite">
      <div className="hq-ask-reply-head">
        <b>{t('note_reply_title')}</b>
        <button type="button" className="a-ib sm" aria-label={t('note_reply_close')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      <p className="a-body-sm a-muted">{t('note_reply_asked', { words })}</p>
      {state.working && !state.reply && <p className="a-body-sm">{needsOk ? t('note_reply_needs') : t('note_reply_working')}</p>}
      {shown.length > 0 && (
        <div className="hq-ask-text">
          {shown.map((line, i) => <p key={i}>{line}</p>)}
        </div>
      )}
      {card.more && <p className="a-cap a-muted">{t('note_reply_more')}</p>}
      <div className="a-dlg-actions">
        <button type="button" className="a-btn secondary compact" onClick={onOpenChat}>
          {t('note_reply_open_chat')}
        </button>
      </div>
    </section>
  )
}

/**
 * Ask HQ from inside a note. The question goes to the main chat as a message that names the note, and the answer comes
 * back here as a card with "Open in chat", so the note is never left to ask and the conversation still lives in the chat.
 */
/** `width` is the note's column width in CSS (a length or `none`), so the field lines up with the text above it. */
export function AskDock({ path, width }: { path: string; width?: string }) {
  const { send } = useWS()
  const navigate = useNavigate()
  const ask = useNoteAsks((s) => s.byNote[path])
  const messages = useThreadStore((s) => (ask ? s.threadMessages[ask.threadId] : undefined))
  const liveContent = useThreadStore((s) => (ask ? (s.live[ask.threadId]?.content ?? null) : null))
  const needsOk = useThreadStore((s) => (ask ? (s.waiting[ask.threadId] ?? false) : false))
  const [words, setWords] = useState('')
  const [busy, setBusy] = useState(false)

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const text = words.trim()
    if (!text || busy) return
    setBusy(true)
    try {
      if (await askFromNote(send, path, text)) setWords('')
      else toastAlert(t('note_ask_failed'))
    } finally {
      setBusy(false)
    }
  }

  const state = ask ? askState(ask, messages ?? [], liveContent) : null
  return (
    <div className="hq-ask-dock" style={width ? ({ '--note-w': width } as CSSProperties) : undefined}>
      {ask && state && (
        <AskReply
          words={ask.words}
          state={state}
          needsOk={needsOk}
          onOpenChat={() => void navigate({ to: '/chat/$id', params: { id: ask.threadId } })}
          onClose={() => useNoteAsks.getState().clear(path)}
        />
      )}
      <form className="hq-ask-field" onSubmit={(e) => void submit(e)}>
        <label className="a-sr" htmlFor={ASK_FIELD_ID}>
          {t('note_ask_label')}
        </label>
        <input
          id={ASK_FIELD_ID}
          className="a-input"
          value={words}
          placeholder={t('note_ask_placeholder')}
          autoComplete="off"
          onChange={(e) => setWords(e.target.value)}
        />
        <button type="submit" className="a-btn" disabled={busy || !words.trim()} aria-label={t('note_ask_send')}>
          <Send className="a-ic sm" aria-hidden="true" />
          <span className="hq-ask-send-label">{t('note_ask_send')}</span>
        </button>
      </form>
    </div>
  )
}
