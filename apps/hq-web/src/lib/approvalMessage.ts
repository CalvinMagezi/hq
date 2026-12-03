// What an approval card quotes: the message HQ is about to send, in the person's terms, not the tool call that sends it.
// The exact call stays one tap away, so nothing is hidden, but a person who never saw a tool name still knows what they allow.

const KEYS = ['message', 'body', 'text', 'content', 'prompt'] as const
const QUOTE_LINES = 2

export interface ApprovalMessage {
  /** The first two lines of the message. */
  lines: string[]
  /** There is more of it than the lines show. */
  more: boolean
}

/** The words of a message among a tool call's arguments, or null when the call is not about sending words. */
export function approvalMessage(args: Record<string, unknown> | null | undefined): ApprovalMessage | null {
  if (!args) return null
  for (const key of KEYS) {
    const value = args[key]
    if (typeof value !== 'string') continue
    const all = value.split('\n').map((l) => l.trim()).filter(Boolean)
    if (all.length === 0) continue
    return { lines: all.slice(0, QUOTE_LINES), more: all.length > QUOTE_LINES }
  }
  return null
}
