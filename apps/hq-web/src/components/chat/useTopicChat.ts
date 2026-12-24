import { useCallback, useEffect, useRef, useState } from 'react'
import { useWS } from '~/context/WebSocketContext'
import { newClientId } from '~/lib/outbox'
import { rejectSend } from '~/lib/chatEvents'
import { chatFrame } from '~/lib/chatFrame'
import { sendFailureKey, stopFailureKey, stopReply } from '~/lib/chatConnection'
import { type useSharedConnection } from '~/lib/connection'
import { loadMessages, threadApi } from '~/lib/threadApi'
import { quickState } from '~/lib/quickReplies'
import { topicsApi } from '~/lib/topicsApi'
import { useHQStore } from '~/store/hqStore'
import { useLiveRunning, useThreadStore, type ThreadMessage } from '~/store/threadStore'
import { t } from '~/strings'
import { useDraft } from './draftStore'
import { type useChatOutbox } from './useChatOutbox'

export type WsSend = ReturnType<typeof useWS>['send']

interface Args {
  topicId: string
  /** The chat the topic's page reported; absent until the first message makes one. */
  known?: string
  connected: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: WsSend
  outbox: ReturnType<typeof useChatOutbox>
}

const NONE: ThreadMessage[] = []

/**
 * A topic's own chat: its draft, its sends and its running reply. Its turns run beside the main chat's, so nothing
 * here waits for main. A message written while this chat is replying or the link is down waits in "Waiting to send".
 */
export function useTopicChat({ topicId, known, connected, connState, send, outbox }: Args) {
  const [made, setMade] = useState<{ topicId: string; threadId: string } | null>(null)
  const threadId = made?.topicId === topicId ? made.threadId : known
  const running = useLiveRunning(threadId)
  const messages = useThreadStore((s) => (threadId ? s.threadMessages[threadId] : undefined)) ?? NONE
  const waitingForOwner = useThreadStore((s) => (threadId ? s.waiting[threadId] === true : false))
  // A rejected send puts its words back under the chat's own id, so the box reads that key once the chat exists.
  const draft = useDraft(threadId ?? `topic:${topicId}`)
  const early = useDraft(`topic:${topicId}`)
  const opening = useRef(false)

  // Words typed before the topic's page said it has a chat move with the box.
  useEffect(() => {
    if (threadId && early.text && !draft.text) {
      draft.setText(early.text)
      early.setText('')
    }
  }, [threadId])

  useEffect(() => {
    if (threadId && connected) void loadMessages(threadId).catch((err) => console.warn('topic chat: could not load', err))
  }, [threadId, connected])

  const say = (words: string) => useHQStore.getState().setSystemNotice(words)

  const sendTo = useCallback(
    (tid: string, content: string, files: ReturnType<typeof draft.takeReady> = [], replyTo?: string) => {
      const clientId = `local-${newClientId()}`
      const store = useThreadStore.getState()
      store.appendMessage(tid, { messageId: clientId, threadId: tid, role: 'user', content, createdAt: Date.now(), attachments: files.length > 0 ? files : undefined, replyTo })
      store.startTurn(tid)
      const sent = send(chatFrame({ threadId: tid, content, clientId, files, replyTo }))
      // The socket closed after the check: undo the message instead of waiting for a reply that cannot come.
      if (!sent) rejectSend(tid, clientId, t(sendFailureKey(connState)), false)
    },
    [send, connState],
  )

  const submit = async (override?: string) => {
    const content = (override ?? draft.text).trim()
    const hasFiles = !override && draft.attachments.some((a) => a.status === 'ready')
    if ((!content && !hasFiles) || opening.current || draft.attachments.some((a) => a.status === 'uploading')) return
    let tid = threadId
    if (!tid) {
      opening.current = true
      try {
        tid = await topicsApi.openChat(topicId)
        setMade({ topicId, threadId: tid })
      } catch {
        say(t('topic_chat_failed'))
        return
      } finally {
        opening.current = false
      }
    }
    if (!connected || running) {
      if (hasFiles) return
      const refused = outbox.enabled ? await outbox.queue(tid, content) : t('outbox_shared_send')
      if (refused) say(refused)
      else if (!override) draft.setText('')
      return
    }
    const files = override ? [] : draft.takeReady()
    // A first message is typed under the topic's key: clear it too, or it comes back the next time.
    if (!override) draft.setText('')
    sendTo(tid, content, files)
  }

  const stop = () => {
    if (!threadId) return
    void stopReply(threadId, send, threadApi.stopThread).then((ok) => {
      if (!ok) say(t(stopFailureKey(connState)))
    })
  }

  /** The buttons under the newest reply, such as "Start it", with what a tap sends. */
  const last = messages.length > 0 ? messages[messages.length - 1] : null
  const quick = !running && last ? quickState(messages, last) : null
  const pickQuick = (text: string) => {
    if (threadId && last && connected && !running) sendTo(threadId, text, [], last.quickKind === 'next' ? undefined : last.messageId)
    else draft.setText(text)
  }

  return {
    threadId,
    messages,
    running,
    waitingForOwner,
    draft,
    submit,
    stop,
    quick: quick && last ? { messageId: last.messageId, state: quick } : null,
    pickQuick,
  }
}
