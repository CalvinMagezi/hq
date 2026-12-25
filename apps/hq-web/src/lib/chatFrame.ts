import { appVia } from '~/lib/appVia'
import type { ChatAttachment } from '~/lib/chatUploads'

export interface ChatFrameInput {
  threadId: string
  content: string
  clientId: string
  files?: ChatAttachment[]
  replaceFrom?: string
  confirmDrop?: boolean
  replyTo?: string
  offRecord?: boolean
  /** The chat is replying: do this beside that job, in a chat of its own, instead of adding to it. */
  newStream?: boolean
}

/** The socket frame that sends one chat message. The chat's composer and the desktop desk bar build it here, so the two cannot drift. */
export function chatFrame(m: ChatFrameInput): object {
  return {
    type: 'chat',
    content: m.content,
    thread_id: m.threadId,
    attachments: m.files ?? [],
    client_id: m.clientId,
    replace_from: m.replaceFrom,
    confirm_drop: m.confirmDrop || undefined,
    via: appVia(),
    reply_to: m.replyTo,
    off_record: m.offRecord || undefined,
    new_stream: m.newStream || undefined,
  }
}
