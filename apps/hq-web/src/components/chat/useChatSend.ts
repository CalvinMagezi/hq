import { type Dispatch, type SetStateAction } from 'react'
import { newClientId } from '~/lib/outbox'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore, type ThreadMessage } from '~/store/threadStore'
import { type useWS } from '~/context/WebSocketContext'
import { toastNotice } from '~/lib/toast'
import { t } from '~/strings'
import { type useSharedConnection } from '~/lib/connection'
import { sendFailureKey, sendNowReply, stopFailureKey, stopReply } from '~/lib/chatConnection'
import { threadApi, newThread } from '~/lib/threadApi'
import { rejectSend } from '~/lib/chatEvents'
import { type ChatAttachment } from '~/lib/chatUploads'
import { chatFrame } from '~/lib/chatFrame'
import { parseSlashCommand, isSlashInput } from './slashInput'
import { isSaved } from './MessageList'
import { type useChatOutbox } from './useChatOutbox'
import { type useEditGuard } from './useEditGuard'
import { restoreDraft, type useDraft } from './draftStore'
import { type Editing, type SendMarks } from './chatViewTypes'

interface Args {
  activeThreadId: string | null
  mainThreadId: string | null
  setActiveThread: (id: string | null) => void
  messages: ThreadMessage[]
  /** A reply is streaming into this chat. */
  liveTurn: boolean
  /** A message sent now starts a job beside the running reply instead of being added to it. */
  beside: boolean
  connected: boolean
  connState: ReturnType<typeof useSharedConnection>
  send: ReturnType<typeof useWS>['send']
  draft: ReturnType<typeof useDraft>
  outboxChat: ReturnType<typeof useChatOutbox>
  editing: Editing | null
  setEditing: Dispatch<SetStateAction<Editing | null>>
  replyTo: ThreadMessage | null
  setReplyTo: Dispatch<SetStateAction<ThreadMessage | null>>
  offRecord: boolean
  setFollowSignal: Dispatch<SetStateAction<number>>
  focusInput: () => void
  /** Asks what an edit would delete from topics, before it is sent (topics on only). */
  guard: ReturnType<typeof useEditGuard>
}

/** Everything that puts a message on its way: the send, the offline wait, edit, regenerate and stop. */
export function useChatSend(a: Args) {
  const { activeThreadId, mainThreadId, setActiveThread, messages, liveTurn, beside, connected, connState, send, draft, outboxChat, editing, setEditing } = a
  const { replyTo, setReplyTo, offRecord, setFollowSignal, focusInput, guard } = a
  const { attachments, takeReady } = draft
  const input = draft.text

  /** There are no slash commands: `/clear` and `/topic` went with New chat. A lone word after a slash is told so; anything longer is ordinary text. */
  const runSlashCommand = (content: string): boolean => {
    const parsed = parseSlashCommand(content)
    if (!parsed) return false
    const retired = parsed.command === '/clear' || parsed.command === '/topic'
    if (retired || (parsed.args === null && /^\/[a-z]+$/.test(parsed.command))) {
      toastNotice(t('chat_slash_unknown'))
      return true
    }
    return false
  }

  /** Shows the message at once and starts the reply; the server's copy replaces it on turn_start. */
  const sendChat = (tid: string, content: string, files: ChatAttachment[], replaceFrom?: string, marks: SendMarks = {}, confirmDrop = false) => {
    const store = useThreadStore.getState()
    if (replaceFrom) store.removeFrom(tid, replaceFrom)
    // `local-` marks it unsaved here; the random rest keeps two devices from ever sharing one, since HQ drops repeats.
    const clientId = `local-${newClientId()}`
    store.appendMessage(tid, {
      messageId: clientId,
      threadId: tid,
      role: 'user',
      content,
      createdAt: Date.now(),
      attachments: files.length > 0 ? files : undefined,
      replyTo: marks.replyTo,
      offRecord: marks.offRecord || undefined,
    })
    store.startTurn(tid)
    setFollowSignal((n) => n + 1)
    const sent = send(
      chatFrame({ threadId: tid, content, clientId, files, replaceFrom, confirmDrop, replyTo: marks.replyTo, offRecord: marks.offRecord }),
    )
    // The socket closed after the connected check: the message never left, so undo it instead of waiting on a reply that cannot come.
    if (!sent) rejectSend(tid, clientId, t(sendFailureKey(connState)), false)
  }

  /** Shows the message and asks for a job beside the running reply. HQ says which chat answers (`stream_update`). */
  const sendBeside = (tid: string, content: string, files: ChatAttachment[], replyToId?: string) => {
    const store = useThreadStore.getState()
    const clientId = `local-${newClientId()}`
    store.appendMessage(tid, { messageId: clientId, threadId: tid, role: 'user', content, createdAt: Date.now(), attachments: files.length > 0 ? files : undefined, replyTo: replyToId })
    setFollowSignal((n) => n + 1)
    const sent = send(chatFrame({ threadId: tid, content, clientId, files, replyTo: replyToId, newStream: true }))
    if (!sent) rejectSend(tid, clientId, t(sendFailureKey(connState)), true)
  }

  const handleSend = async (overrideContent?: string) => {
    // With the socket down a plain message waits in the outbox; anything else waits for the socket.
    // The same wait holds while a reply runs: a plain message goes out when that reply ends.
    const aside = beside && connected
    if (!aside && (!connected || liveTurn) && (await queueOffline(overrideContent))) return
    // A send on a closed socket is dropped, which would leave the chat stuck on "working".
    if (!connected || (liveTurn && !aside) || attachments.some((a) => a.status === 'uploading')) return
    const content = overrideContent ?? input.trim()
    const kept = overrideContent ? [] : editing?.attachments ?? []
    if (!content && kept.length === 0 && !attachments.some((a) => a.status === 'ready')) return
    const files = overrideContent ? [] : [...kept, ...takeReady()]
    const replaceFrom = overrideContent ? undefined : editing?.messageId
    // An edit that would also remove messages kept in topics asks first, while the text is still in the box.
    if (replaceFrom) {
      const impact = await guard.check(replaceFrom)
      if (impact) {
        guard.ask(impact, () => void handleSend())
        return
      }
    }
    // An edit keeps what the edited message answered and how it was sent; a new message takes the
    // composer's reply and switch.
    const marks: SendMarks = editing && !overrideContent
      ? { replyTo: editing.replyTo, offRecord: editing.offRecord }
      : { replyTo: replyTo?.messageId, offRecord }
    setEditing(null)
    setReplyTo(null)
    // Before the chat list has loaded nothing is open yet: a message still goes to the main chat, never a new one.
    let tid = activeThreadId ?? mainThreadId
    if (tid && tid !== activeThreadId) setActiveThread(tid)
    if (!tid) {
      try {
        tid = await newThread()
        setActiveThread(tid)
      } catch (err) {
        console.error('ChatView: failed to create a chat', err)
        return
      }
    }
    if (!replaceFrom && files.length === 0 && isSlashInput(content) && runSlashCommand(content)) return
    if (aside && !replaceFrom) sendBeside(tid, content, files, marks.replyTo)
    else sendChat(tid, content, files, replaceFrom, marks, replaceFrom ? guard.take() : false)
    // Only into an empty box: a send that failed has already put its own words back.
    if (replaceFrom && editing?.typed) restoreDraft(tid, editing.typed)
  }

  /** Puts a typed message in "Waiting to send" while HQ cannot be reached. Returns whether it did. */
  const queueOffline = async (overrideContent?: string): Promise<boolean> => {
    const content = overrideContent ?? input.trim()
    if (!outboxChat.enabled || !content || editing || attachments.length > 0 || !activeThreadId) return false
    // The outbox keeps plain words only. An off-the-record message must never go out as an ordinary
    // one, so it waits in the composer instead.
    if (offRecord || replyTo) {
      // Said out loud, or pressing send on a reply while HQ is busy looks like nothing happened.
      useHQStore.getState().setSystemNotice(t(offRecord ? 'chat_off_record_waits' : 'chat_reply_waits'))
      return true
    }
    const refused = await outboxChat.queue(activeThreadId, content, undefined, beside)
    if (refused) {
      useHQStore.getState().setSystemNotice(refused)
      return true
    }
    if (!overrideContent) draft.setText('')
    return true
  }

  const startEdit = (m: ThreadMessage) => {
    // Moving to another message mid-edit keeps what was typed before the first one.
    setEditing({ messageId: m.messageId, attachments: m.attachments ?? [], replyTo: m.replyTo, offRecord: m.offRecord, typed: editing ? editing.typed : draft.text })
    draft.setText(m.content)
    focusInput()
  }

  /** Runs the last question again: it and the reply after it are replaced. */
  const regenerate = async () => {
    if (!activeThreadId || !connected || liveTurn) return
    const question = [...messages].reverse().find((m) => m.role === 'user' && isSaved(m))
    if (question) {
      const impact = await guard.check(question.messageId)
      if (impact) {
        guard.ask(impact, () => void regenerate())
        return
      }
      sendChat(activeThreadId, question.content, question.attachments ?? [], question.messageId, { replyTo: question.replyTo, offRecord: question.offRecord }, guard.take())
    }
  }

  const handleStop = () => {
    if (!activeThreadId) return
    void stopReply(activeThreadId, send, threadApi.stopThread).then((ok) => {
      if (!ok) useHQStore.getState().setSystemNotice(t(stopFailureKey(connState)))
    })
  }

  /** A message HQ is holding for its next step cuts in: the reply ends and HQ answers the message now. */
  const handleSendNow = () => {
    if (!activeThreadId) return
    void sendNowReply(activeThreadId, send, threadApi.sendNowThread).then((ok) => {
      if (!ok) useHQStore.getState().setSystemNotice(t(stopFailureKey(connState)))
    })
  }

  /** The last saved message of mine goes back in the box to be changed and sent again. */
  const editLast = () => {
    const mine = [...messages].reverse().find((m) => m.role === 'user' && isSaved(m))
    if (mine && !liveTurn) startEdit(mine)
  }

  return { sendChat, handleSend, startEdit, regenerate, handleStop, handleSendNow, editLast }
}
