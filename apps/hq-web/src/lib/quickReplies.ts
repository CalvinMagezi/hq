import type { ThreadMessage } from '~/store/threadStore'

/** A card's buttons stop being offered after this long: by then the situation has moved on. */
export const QUICK_REPLY_MAX_AGE_MS = 24 * 60 * 60 * 1000

/** What a card with quick replies shows: its buttons, or the answer that was given, or nothing. */
export type QuickState = { kind: 'open'; options: string[] } | { kind: 'answered'; text: string } | null

/**
 * The state of one card, worked out from the messages themselves so every device agrees: a card is
 * answered when a later message of the owner replies to it, by a tap or by typing.
 */
export function quickState(messages: ThreadMessage[], card: ThreadMessage, now = Date.now()): QuickState {
  if (card.role !== 'assistant' || !card.quickReplies || card.messageId.startsWith('streamed-')) return null
  const answer = messages.find((m) => m.role === 'user' && m.replyTo === card.messageId)
  if (answer) return { kind: 'answered', text: answer.content }
  if (now - card.createdAt > QUICK_REPLY_MAX_AGE_MS) return null
  return { kind: 'open', options: card.quickReplies }
}
