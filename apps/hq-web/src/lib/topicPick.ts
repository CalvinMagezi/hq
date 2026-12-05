// Picking messages to fold into a topic or to move out of one. The picked set is plain ids; what may be picked follows the
// server's own rule: a message saved in the main chat, and never one off the record (those are never grouped).

import type { ThreadMessage } from '~/store/threadStore'

/** Unsaved messages carry a local id until the server has them. */
const isSaved = (id: string): boolean => !id.startsWith('local-') && !id.startsWith('streamed-')

export const pickable = (m: ThreadMessage): boolean => isSaved(m.messageId) && !m.offRecord

/** The set with `id` added, or removed when it was there. */
export function toggled(ids: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(ids)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  return next
}

/** The picked ids in the order the messages are shown, which is the order the server files them. */
export function inOrder(messages: ThreadMessage[], ids: ReadonlySet<string>): string[] {
  return messages.filter((m) => ids.has(m.messageId)).map((m) => m.messageId)
}
