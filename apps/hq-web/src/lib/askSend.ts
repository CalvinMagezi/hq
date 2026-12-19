// An answered ask can carry a sentence for the owner's own chat message (`send` in the answer's reply), the way a
// night ask starts work: the owner picked "start the night", so the chat says so in the owner's name. This is the
// one place that sends it, so the card, the Inbox row and the chat all do it the same way and only once.

import { chatFrame } from './chatFrame'
import type { AnswerResult } from './askApi'

/** A sentence longer than this is not a sentence; it is cut rather than sent whole. */
export const MAX_LINE = 1000

/** The sentence to send and the refusal to show, each trimmed and bounded, or null when the reply holds none. */
export function lineOf(res: Pick<AnswerResult, 'send' | 'refused'> | null | undefined): { send: string | null; refused: string | null } {
  const clean = (v: unknown): string | null => {
    if (typeof v !== 'string') return null
    const t = v.trim()
    return t.length === 0 ? null : t.slice(0, MAX_LINE)
  }
  return { send: clean(res?.send), refused: clean(res?.refused) }
}

/**
 * The same ask always makes the same client id, and HQ drops a repeated one, so a sentence that goes twice (a slow
 * answer retried, two windows) still lands once in the chat.
 */
export function lineClientId(askId: string): string {
  return `local-ask-${askId}`
}

export interface LineParts {
  askId: string
  text: string
  /** The live socket: true when the frame left. */
  send: (frame: object) => boolean
  /** The one chat's id, or null when HQ cannot say. */
  mainThread: () => Promise<string | null>
  /** Holds the message for the outbox when the socket is down; the refusal sentence, or null when it is kept. */
  queue: (threadId: string, text: string, clientId: string) => Promise<string | null>
}

/** `sent` went out now, `queued` waits in the outbox for the socket, `failed` is in neither place. */
export type LineResult = 'sent' | 'queued' | 'failed'

export async function sendAnswerLine(p: LineParts): Promise<LineResult> {
  const clientId = lineClientId(p.askId)
  let threadId: string | null
  try {
    threadId = await p.mainThread()
  } catch {
    return 'failed'
  }
  if (!threadId) return 'failed'
  if (p.send(chatFrame({ threadId, content: p.text, clientId }))) return 'sent'
  try {
    return (await p.queue(threadId, p.text, clientId)) === null ? 'queued' : 'failed'
  } catch {
    return 'failed'
  }
}
