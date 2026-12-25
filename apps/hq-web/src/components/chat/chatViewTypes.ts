import { type ChatAttachment } from '~/lib/chatUploads'

/** A saved user message being rewritten in the composer; sending replaces it and everything after. */
export interface Editing {
  messageId: string
  attachments: ChatAttachment[]
  /** The edited message's marks, kept on its replacement. */
  replyTo?: string
  offRecord?: boolean
  /** What was half typed in the box when the edit began; it comes back when the edit ends. */
  typed?: string
}

/** How a message goes out beyond its words: what it answers, and whether it is off the record. */
export interface SendMarks {
  replyTo?: string
  offRecord?: boolean
}

/** A reply alert links here with the chat to open. */
export const THREAD_PARAM = 'thread'
/** "Ask HQ" and a note's Ask HQ link here with their words waiting in the main chat's box. */
export const COMPOSE_PARAM = 'compose'
/** From here the details pane is docked and always shown. */
export const DOCKED_QUERY = '(min-width: 1400px)'
export const FOCUS_DELAY_MS = 50
