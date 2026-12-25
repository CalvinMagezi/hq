import { useEffect, useRef, useState } from 'react'
import { Loader2 } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { t } from '~/strings'
import { threadApi, toThreadMessage } from '~/lib/threadApi'
import { getMessageWindow, type MessageWindow } from '~/lib/threadSearchApi'
import type { ThreadMessage } from '~/store/threadStore'
import { ChatBubble, type Quoted } from './ChatBubble'
import { quotedFor } from './MessageList'
import './chat.css'
import { HqHttpError } from '~/lib/hqAuth'
import { lockNow } from '~/lib/appLock'

const HTTP_LOCKED = 423

interface Props {
  threadId: string
  messageId: string
  title: string
  onClose: () => void
  /** Opens the chat itself, at its newest message. */
  onOpenChat: (threadId: string) => void
}

/** How many more messages one press of Earlier or Later brings in. */
const PAGE = 20

/**
 * A search result opened at its place: the message and its neighbours, read-only, with Earlier and
 * Later to walk the chat from there. It reads straight from the server and never touches the open
 * chat's own history, so a reply that is streaming is not disturbed.
 */
export function MessageWindowSheet({ threadId, messageId, title, onClose, onOpenChat }: Props) {
  const [win, setWin] = useState<MessageWindow | null>(null)
  const [gone, setGone] = useState(false)
  const [busy, setBusy] = useState<'older' | 'newer' | null>(null)
  const targetRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    let live = true
    setWin(null)
    setGone(false)
    getMessageWindow(threadId, messageId)
      .then((w) => live && setWin(w))
      .catch((err) => {
        // A Private chat while the app is locked: ask for the PIN instead of calling it gone.
        if (err instanceof HqHttpError && err.status === HTTP_LOCKED) lockNow()
        if (live) setGone(true)
      })
    return () => {
      live = false
    }
  }, [threadId, messageId])

  // Land on the message that matched, once, when the first window arrives.
  const landed = useRef(false)
  useEffect(() => {
    if (win && !landed.current) {
      landed.current = true
      const hit = targetRef.current
      // A message taller than the sheet starts at its first line, not somewhere in its middle.
      const tall = !!hit && hit.offsetHeight > (hit.closest('.a-sheet-body')?.clientHeight ?? Infinity)
      hit?.scrollIntoView({ block: tall ? 'start' : 'center' })
    }
  }, [win])

  const more = async (dir: 'older' | 'newer') => {
    if (!win || busy) return
    setBusy(dir)
    try {
      if (dir === 'older') {
        const first = win.messages[0]
        const page = (await threadApi.getMessages(threadId, PAGE, first.messageId)).map(toThreadMessage)
        setWin({ ...win, messages: [...page, ...win.messages], hasOlder: page.length === PAGE })
      } else {
        const last = win.messages[win.messages.length - 1]
        const page = (await threadApi.getMessagesAfter(threadId, PAGE, last.messageId)).map(toThreadMessage)
        setWin({ ...win, messages: [...win.messages, ...page], hasNewer: page.length === PAGE })
      }
    } catch {
      setGone(true)
    } finally {
      setBusy(null)
    }
  }

  return (
    <Sheet
      title={t('chat_window_title', { title: title || t('chat_new_chat') })}
      onClose={onClose}
      placement="side"
      className="hq-window-sheet"
      footer={
        <button type="button" className="a-btn" onClick={() => onOpenChat(threadId)}>
          {t('chat_window_open')}
        </button>
      }
    >
      {gone && <p className="a-body-sm a-muted">{t('chat_window_gone')}</p>}
      {!win && !gone && <Loader2 className="a-ic animate-spin" aria-label={t('chat_search_working')} />}
      {win && (
        <div className="hq-window">
          {win.hasOlder && <LoadButton busy={busy === 'older'} label={t('chat_window_earlier')} onClick={() => void more('older')} />}
          {win.messages.map((m) => (
            <div key={m.messageId} ref={m.messageId === messageId ? targetRef : undefined} className={m.messageId === messageId ? 'hq-window-hit' : undefined} aria-current={m.messageId === messageId ? 'true' : undefined}>
              <Bubble m={m} quoted={quotedFor(win.messages, m.replyTo)} />
            </div>
          ))}
          {win.hasNewer && <LoadButton busy={busy === 'newer'} label={t('chat_window_later')} onClick={() => void more('newer')} />}
        </div>
      )}
    </Sheet>
  )
}

function Bubble({ m, quoted }: { m: ThreadMessage; quoted: Quoted | undefined }) {
  return (
    <ChatBubble
      message={{
        id: m.messageId,
        role: m.role,
        content: m.content,
        timestamp: m.createdAt,
        toolSteps: m.toolSteps,
        stepCredits: m.stepCredits,
        reasoning: m.reasoning,
        attachments: m.attachments,
        stopped: m.stopped,
        driver: m.driver,
        viaMcp: m.viaMcp,
        recordedVia: m.recordedVia,
        spoken: m.spoken,
      }}
      quoted={quoted}
    />
  )
}

function LoadButton({ busy, label, onClick }: { busy: boolean; label: string; onClick: () => void }) {
  return (
    <div className="hq-thread-older">
      <button type="button" className="a-btn quiet compact" onClick={onClick} disabled={busy}>
        {busy && <Loader2 className="a-ic sm animate-spin" aria-hidden="true" />}
        {label}
      </button>
    </div>
  )
}
