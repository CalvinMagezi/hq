// Which topics the Topics page shows, and in what order. The server says what is running and what waits on the owner; this
// only sorts it (the phone's rules, TopicListRules.kt).

import type { Topic } from './topicsApi'

const NEW_FOR_MS = 24 * 60 * 60 * 1000

export const topicNeedsOwner = (t: Topic): boolean => t.needsOwner || t.chat?.needsOwner === true
export const topicRunning = (t: Topic): boolean => t.running || t.chat?.running === true

const lastAt = (t: Topic): string => {
  const reply = t.chat?.lastReplyAt ?? ''
  return reply > t.lastActivityAt ? reply : t.lastActivityAt
}

export interface TopicSections {
  needs: Topic[]
  working: Topic[]
  recent: Topic[]
  settled: Topic[]
}

/** What waits on the owner, what HQ is working on, the other open ones newest first, then the settled ones. */
export function topicSections(all: Topic[], chats: Topic[]): TopicSections {
  const chatOf = new Map(chats.map((t) => [t.id, t.chat]))
  const newest = all.map((t) => ({ ...t, chat: t.chat ?? chatOf.get(t.id) })).sort((a, b) => lastAt(b).localeCompare(lastAt(a)))
  const out: TopicSections = { needs: [], working: [], recent: [], settled: [] }
  for (const t of newest) out[topicNeedsOwner(t) ? 'needs' : topicRunning(t) ? 'working' : t.state === 'settled' ? 'settled' : 'recent'].push(t)
  return out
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
