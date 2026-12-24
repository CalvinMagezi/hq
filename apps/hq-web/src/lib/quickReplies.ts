import type { ThreadMessage } from '~/store/threadStore'

/** A card's buttons stop being offered after this long: by then the situation has moved on. */
export const QUICK_REPLY_MAX_AGE_MS = 24 * 60 * 60 * 1000

/**
 * What HQ says a card's buttons are (`meta.quick_kind`). `ask`: a question, one answer closes it.
 * `steps`: things to work on, ticked off one by one. `next`: what to say next, gone once the chat moves on.
 */
export type QuickKind = 'ask' | 'steps' | 'next'

/** What a card with quick replies shows: its buttons (with the ones already tapped), or the answer that was given, or nothing. */
export type QuickState =
  | { kind: 'open'; options: string[]; done?: string[]; next?: boolean }
  | { kind: 'answered'; text: string }
  | null

/**
 * The state of one card, worked out from the messages themselves so every device agrees: a question is
 * answered when a later message of the owner replies to it, by a tap or by typing, and a step is done
 * when the owner has sent its words since.
 */
export function quickState(messages: ThreadMessage[], card: ThreadMessage, now = Date.now()): QuickState {
  if (card.role !== 'assistant' || !card.quickReplies || card.messageId.startsWith('streamed-')) return null
  const old = now - card.createdAt > QUICK_REPLY_MAX_AGE_MS
  if (card.quickKind === 'next' || card.quickKind === 'steps') {
    const at = messages.findIndex((m) => m.messageId === card.messageId)
    const since = messages.slice(at + 1).filter((m) => m.role === 'user')
    if (card.quickKind === 'next') return old || since.length > 0 ? null : { kind: 'open', options: card.quickReplies, next: true }
    // A step tapped while HQ was busy waited in line, and what waits in line cannot carry the card it answers.
    const sent = new Set(since.filter((m) => !m.replyTo || m.replyTo === card.messageId).map((m) => m.content.trim()))
    const done = card.quickReplies.filter((o) => sent.has(o))
    const options = old ? [] : card.quickReplies.filter((o) => !sent.has(o))
    return options.length + done.length > 0 ? { kind: 'open', options, done } : null
  }
  const answer = messages.find((m) => m.role === 'user' && m.replyTo === card.messageId)
  if (answer) return { kind: 'answered', text: answer.content }
  return old ? null : { kind: 'open', options: card.quickReplies }
}
