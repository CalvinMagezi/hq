import { useRef, useState } from 'react'
import { newClientId } from '~/lib/outbox'
import { rejectSend } from '~/lib/chatEvents'
import { sendFailureKey } from '~/lib/chatConnection'
import { type useSharedConnection } from '~/lib/connection'
import { sendMode, topicChatFrame } from '~/lib/topicSend'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore } from '~/store/threadStore'
import { type useWS } from '~/context/WebSocketContext'
import { t } from '~/strings'
import { type useChatOutbox } from './useChatOutbox'

export type WsSend = ReturnType<typeof useWS>['send']

interface Args {
  mainThreadId: string | null
  topicId: string
  connected: boolean
  /** A reply is running in the one chat. */
  replying: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: WsSend
  outbox: ReturnType<typeof useChatOutbox>
  onSent?: () => void
}

/**
 * Sends from a topic's own box. Free chat: it goes at once and shows as sent. While HQ replies in main, or the link is
 * down, it waits in the same "Waiting to send" list the main box uses, keeping its topic, and goes out when it can.
 */
export function useTopicSend(a: Args) {
  const { mainThreadId, topicId, connected, replying, connState, send, outbox, onSent } = a
  const [text, setText] = useState('')
  /** Messages sent from this topic that the server's copy has not replaced yet. */
  const mine = useRef(new Set<string>())

  const submit = async () => {
    const content = text.trim()
    if (!content || !mainThreadId) return
    if (sendMode(connected, replying) === 'wait') {
      const refused = outbox.enabled ? await outbox.queue(mainThreadId, content, topicId) : t('outbox_shared_send')
      if (refused) {
        useHQStore.getState().setSystemNotice(refused)
        return
      }
      setText('')
      return
    }
    const clientId = `local-${newClientId()}`
    mine.current.add(clientId)
    const store = useThreadStore.getState()
    store.appendMessage(mainThreadId, { messageId: clientId, threadId: mainThreadId, role: 'user', content, createdAt: Date.now() })
    store.startTurn(mainThreadId)
    setText('')
    const sent = send(topicChatFrame({ content, threadId: mainThreadId, topicId, clientId }))
    // The socket closed after the check: undo the message instead of waiting for a reply that cannot come.
    if (!sent) rejectSend(mainThreadId, clientId, t(sendFailureKey(connState)), false)
    onSent?.()
  }

  return { text, setText, submit, mine, waiting: outbox.entries.filter((e) => (e.payload as { topic?: string }).topic === topicId), queueNote: connected && replying }
}
