// Which topics the Topics page shows, and in what order. The server says what is running and what waits on the owner; this
// only sorts it (the phone's rules, TopicListRules.kt).

import type { Topic } from './topicsApi'

const NEW_FOR_MS = 24 * 60 * 60 * 1000

export const topicNeedsOwner = (t: Topic): boolean => t.needsOwner || t.chat?.needsOwner === true
export const topicRunning = (t: Topic): boolean => t.running || t.chat?.running === true
/** HQ answered in the topic's own chat since the owner last looked at it. */
export const topicUnread = (t: Topic): boolean => t.chat?.unread === true

export type TopicNow = 'needs' | 'working' | 'unread'
/** What goes on in a topic, for the card that leads there. What waits for the owner says so first. */
export const topicCardNow = (t: Topic | undefined): TopicNow | null =>
  !t ? null : topicNeedsOwner(t) ? 'needs' : topicRunning(t) ? 'working' : topicUnread(t) ? 'unread' : null

const lastAt = (t: Topic): string => {
  const reply = t.chat?.lastReplyAt ?? ''
  return reply > t.lastActivityAt ? reply : t.lastActivityAt
}

export interface TopicSections {
  needs: Topic[]
  unread: Topic[]
  working: Topic[]
  recent: Topic[]
  settled: Topic[]
}

/** What waits on the owner, new answers, what HQ is working on, the other open ones newest first, then the settled ones. */
export function topicSections(all: Topic[]): TopicSections {
  const newest = [...all].sort((a, b) => lastAt(b).localeCompare(lastAt(a)))
  const out: TopicSections = { needs: [], unread: [], working: [], recent: [], settled: [] }
  for (const t of newest) out[topicNeedsOwner(t) ? 'needs' : topicRunning(t) ? 'working' : topicUnread(t) ? 'unread' : t.state === 'settled' ? 'settled' : 'recent'].push(t)
  return out
}

/** The topic whose own chat is this thread. */
export function topicOfThread(all: Topic[] | undefined, threadId: string | undefined): Topic | undefined {
  return threadId ? all?.find((t) => t.chat?.threadId === threadId) : undefined
}

/** The topics whose name, tag or line of where it stands holds the words. */
export function matchingTopics(all: Topic[], query: string): Topic[] {
  const asked = query.trim().replace(/^#/, '').toLowerCase()
  return asked ? all.filter((t) => [t.name, t.tag, t.line ?? ''].some((s) => s.toLowerCase().includes(asked))) : all
}

/** Made within the last day, so a topic HQ has just sorted out stands apart from the ones already known. */
export function isNewTopic(t: Topic, now: number): boolean {
  const made = Date.parse(t.createdAt)
  return Number.isFinite(made) && now - made < NEW_FOR_MS
}
