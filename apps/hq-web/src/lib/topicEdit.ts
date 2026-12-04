// Edit and regenerate delete every later message in the one chat, across topics (docs/TOPICS_CONTRACT.md section 7).
// The server guards it; these are the words, and the choice of when to ask before sending.

import { t, tn } from '~/strings'
import type { TopicRef } from './topicsApi'

export interface EditImpact {
  messages: number
  topics: TopicRef[]
}

/** "This also removes 3 later messages that belong to Supplier quote and Portfolio." Only when something would go. */
export function dropLine(impact: EditImpact): string {
  const names = impact.topics.map((x) => x.name)
  const topics = names.length === 0 ? t('topic_edit_drop_topics') : names.length === 1 ? names[0] : `${names.slice(0, -1).join(', ')} ${t('topic_and')} ${names[names.length - 1]}`
  return tn('topic_edit_drop_line', impact.messages, { topics })
}

/** The words for a `chat_rejected` the topic guard sent; any other reason stays as the server wrote it. */
export function rejectionWords(reason: string): string {
  if (reason === 'edit_blocked_by_topics') return t('topic_edit_blocked')
  if (reason === 'edit_drops_topic_messages') return t('topic_edit_drops')
  return reason
}
