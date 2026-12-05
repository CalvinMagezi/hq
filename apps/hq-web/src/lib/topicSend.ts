// A message written inside a topic is the same chat message with one more field: `topic` (docs/TOPICS_CONTRACT.md
// section 7). The server files the message and HQ's reply in that topic; what HQ sees does not change.

import { appVia } from './appVia'

export interface TopicFrameArgs {
  content: string
  /** The main chat's id: a topic is a view over it, never a chat of its own. */
  threadId: string
  topicId: string
  clientId: string
}

/** The `chat` frame for a message sent from a topic. */
export function topicChatFrame(a: TopicFrameArgs): Record<string, unknown> {
  return { type: 'chat', content: a.content, thread_id: a.threadId, topic: a.topicId, client_id: a.clientId, attachments: [], via: appVia() }
}

/** What the box does with a message: send it now, or leave it waiting (HQ answers one thing at a time in the one chat). */
export function sendMode(connected: boolean, replying: boolean): 'now' | 'wait' {
  return connected && !replying ? 'now' : 'wait'
}
