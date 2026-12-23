import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { WaitingButtons } from '~/components/notifications/WaitingButtons'
import { useWS } from '~/context/WebSocketContext'
import { allowLabel, allowKeyHint, allowTone } from '~/components/ui/ApprovalCard'
import { chatFrame } from '~/lib/chatFrame'
import { BAR_LIST_LIMIT, BAR_POLL_MS, HIDE_ADDRESS, OTHER_ACTION, SAFE_ACTION, barCanAnswer, barCanTap, barKeyAction, barStack } from '~/lib/deskBar'
import { answerAsk, type AskAnswers } from '~/lib/askApi'
import { HqHttpError } from '~/lib/hqAuth'
import { trayLine } from '~/lib/needsTray'
import { executeNotificationAction, fetchNotificationsClient, type NotificationItem } from '~/lib/notificationsApi'
import { newClientId } from '~/lib/outbox'
import { threadApi } from '~/lib/threadApi'
import type { WaitingCall } from '~/lib/waiting'
import { useHQStore } from '~/store/hqStore'
import { t } from '~/strings'

const HTTP_CONFLICT = 409
const QUERY_KEY = ['desk-bar-requests']

/** Asks the desktop app to hide the bar. The app refuses the move and hides; in a browser it does nothing. */
function hideBar() {
  window.location.href = HIDE_ADDRESS
}

/** The slim desk bar: what waits for the owner, the answer a key gives, and a box that sends to HQ's chat. */
export function DeskBar() {
  const client = useQueryClient()
  const { send, connected } = useWS()
  const working = useHQStore((s) => s.workingHelpersCount)
  const box = useRef<HTMLTextAreaElement>(null)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const list = useQuery({
    queryKey: QUERY_KEY,
    queryFn: async () => (await fetchNotificationsClient({ state: 'pending', limit: BAR_LIST_LIMIT })).notifications,
    refetchInterval: BAR_POLL_MS,
  })
  const stack = barStack(list.data ?? [])
  const [shownId, setShownId] = useState<string | null>(null)
  const index = Math.max(0, stack.findIndex((i) => i.id === shownId))
  const shown = stack[index]
  // Only a plain approval has keys; anything else is answered by its own buttons.
  const top = shown && barCanAnswer(shown) ? shown : undefined

  const run = async (answered: () => unknown) => {
    setBusy(true)
    setError(null)
    try {
      await answered()
    } catch (err) {
      // Another screen answered it first: nothing to say.
      if (!(err instanceof HqHttpError && err.status === HTTP_CONFLICT)) setError(t('deskbar_answer_failed'))
    } finally {
      setBusy(false)
      await client.invalidateQueries({ queryKey: QUERY_KEY })
    }
  }
  const answer = (item: NotificationItem, action: string) => run(() => executeNotificationAction(item.id, action))
  const onCall = (item: NotificationItem, call: WaitingCall) => {
    if (call.type === 'action') void answer(item, call.action)
    else if (call.type === 'ask') void run(() => answerAsk(call.ask_id, call.answers as AskAnswers))
  }

  const sendText = async () => {
    const content = text.trim()
    if (!content) return
    setError(null)
    try {
      const res = await threadApi.listThreads()
      const threadId = res.main_thread_id ?? res.threads[0]?.thread_id
      const sent = Boolean(threadId) && send(chatFrame({ threadId: threadId as string, content, clientId: `local-${newClientId()}` }))
      if (!sent) return setError(t('deskbar_send_failed'))
      setText('')
      hideBar()
    } catch {
      setError(t('deskbar_send_failed'))
    }
  }

  // The bar opens with the keyboard on the request, so one Enter answers it.
  useEffect(() => {
    if (top) document.getElementById('desk-bar-request')?.focus()
    else box.current?.focus()
  }, [top?.id])

  // Summoned again, the bar gets the keyboard back on its request, or on the box when none waits.
  useEffect(() => {
    const refocus = () => (top ? document.getElementById('desk-bar-request') : box.current)?.focus()
    window.addEventListener('focus', refocus)
    return () => window.removeEventListener('focus', refocus)
  }, [top])

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const target = e.target as HTMLElement
    const action = barKeyAction({
      key: e.key,
      altKey: e.altKey,
      metaKey: e.metaKey,
      ctrlKey: e.ctrlKey,
      shiftKey: e.shiftKey,
      isComposing: e.nativeEvent.isComposing,
      inMessageBox: target === box.current,
      hasRequest: Boolean(top),
      busy,
      targetHandlesOwnEnter: Boolean(target.closest('button, summary, a')),
    })
    if (action === 'ignore') return
    e.preventDefault()
    if (action === 'hide') hideBar()
    else if (action === 'to-message') box.current?.focus()
    else if (top) void answer(top, action === 'safe' ? SAFE_ACTION : OTHER_ACTION)
  }

  function request() {
    if (top) {
      return (
        <section id="desk-bar-request" className="hq-bar-request" tabIndex={0} aria-label={top.title}>
          <div className="hq-bar-want">
            <b className="a-body-sm-b">{top.title}</b>
            <span className="a-cap a-muted">{trayLine(top)}</span>
          </div>
          <div className="hq-bar-actions">
            <button type="button" className="a-btn safe" disabled={busy} onClick={() => void answer(top, SAFE_ACTION)}>
              {t('notice_action_decline')}
              <kbd className="a-kbd" aria-hidden="true">{t('approval_kbd_safe')}</kbd>
            </button>
            <button
              type="button"
              className={allowTone(top.metadata.approval?.loses) === 'danger' ? 'a-btn danger' : 'a-btn secondary'}
              disabled={busy}
              onClick={() => void answer(top, OTHER_ACTION)}
            >
              {allowLabel(top.metadata.approval?.loses, top.metadata.approval?.verb)}
              <kbd className="a-kbd" aria-hidden="true">{allowKeyHint()}</kbd>
            </button>
          </div>
        </section>
      )
    }
    if (!shown) return <p className="hq-bar-none a-body-sm a-muted">{t('deskbar_none')}</p>
    const tap = barCanTap(shown)
    return (
      <section className="hq-bar-request" aria-label={shown.title}>
        <div className="hq-bar-want">
          <b className="a-body-sm-b">{shown.title}</b>
          <span className="a-cap a-muted">{tap ? trayLine(shown) : t('deskbar_open_hq')}</span>
        </div>
        {tap && shown.waiting && <WaitingButtons buttons={shown.waiting.buttons} disabled={busy} onCall={(call) => onCall(shown, call)} />}
      </section>
    )
  }

  return (
    <div className="hq-bar" onKeyDown={onKeyDown} data-testid="desk-bar">
      <header className="hq-bar-top">
        <span className="hq-bar-mark" aria-hidden="true"><span className="a-mark" /></span>
        <b>{t('deskbar_name')}</b>
        <span className="a-cap a-muted">{t('deskbar_at_work', { n: working })}</span>
        <span className="a-cap a-warn-t">{t('deskbar_waiting', { n: stack.length })}</span>
        <kbd className="a-kbd hq-bar-chip">{t('deskbar_hides')}</kbd>
      </header>
      {request()}
      {stack.length > 1 && (
        <nav className="hq-tray-steps">
          <button type="button" className="a-btn secondary compact" disabled={index === 0} onClick={() => setShownId(stack[index - 1].id)}>
            {t('tray_previous')}
          </button>
          <span className="a-cap a-muted">{t('tray_position', { n: index + 1, total: stack.length })}</span>
          <button
            type="button"
            className="a-btn secondary compact"
            disabled={index === stack.length - 1}
            onClick={() => setShownId(stack[index + 1].id)}
          >
            {t('tray_next')}
          </button>
        </nav>
      )}
      <p className="a-cap a-muted hq-bar-hint">{t('deskbar_hint')}</p>
      <form
        className="hq-bar-send"
        onSubmit={(e) => {
          e.preventDefault()
          void sendText()
        }}
      >
        <textarea
          ref={box}
          rows={1}
          value={text}
          placeholder={t('deskbar_placeholder')}
          aria-label={t('deskbar_placeholder')}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              e.stopPropagation()
              void sendText()
            }
          }}
        />
        <button type="submit" className="a-btn" disabled={!connected || !text.trim()}>
          {t('deskbar_send')}
        </button>
      </form>
      {error && <p role="alert" className="a-cap a-warn-t">{error}</p>}
    </div>
  )
}
