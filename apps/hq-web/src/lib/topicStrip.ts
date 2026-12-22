// Which topics the strip over the chat shows, and in what order. The server says what is running and what waits on the
// owner; this only sorts it.

import type { Topic } from './topicsApi'
import type { TopicRef } from './topicRef'

export const STRIP_MAX = 6

export const topicNeedsOwner = (t: Topic): boolean => t.needsOwner || t.chat?.needsOwner === true
export const topicRunning = (t: Topic): boolean => t.running || t.chat?.running === true

const lastAt = (t: Topic): string => {
  const reply = t.chat?.lastReplyAt ?? ''
  return reply > t.lastActivityAt ? reply : t.lastActivityAt
}

const rank = (t: Topic): number => (topicNeedsOwner(t) ? 0 : topicRunning(t) ? 1 : 2)

/** Waiting on the owner first, then running, then the newest. The open topic is always one of them. */
export function stripTopics(chats: Topic[], opened: TopicRef | undefined, max = STRIP_MAX): (TopicRef & { needs: boolean; running: boolean })[] {
  const sorted = [...chats].sort((a, b) => rank(a) - rank(b) || lastAt(b).localeCompare(lastAt(a)))
  const shown = sorted.slice(0, max)
  if (opened && !shown.some((t) => t.id === opened.id)) {
    const found = sorted.find((t) => t.id === opened.id)
    if (shown.length === max) shown.pop()
    return [...shown.map(entry), found ? entry(found) : { ...opened, needs: false, running: false }]
  }
  return shown.map(entry)
}

const entry = (t: Topic) => ({ id: t.id, tag: t.tag, name: t.name, needs: topicNeedsOwner(t), running: topicRunning(t) })

export interface TopicSections {
  running: Topic[]
  recent: Topic[]
  settled: Topic[]
}

/** The topics list: what is running or waiting, then the other open ones newest first, then the settled ones. */
export function topicSections(all: Topic[], chats: Topic[]): TopicSections {
  const chatOf = new Map(chats.map((t) => [t.id, t.chat]))
  const rows = all.map((t) => ({ ...t, chat: t.chat ?? chatOf.get(t.id) }))
  const newest = [...rows].sort((a, b) => lastAt(b).localeCompare(lastAt(a)))
  const busy = (t: Topic) => topicNeedsOwner(t) || topicRunning(t)
  return {
    running: newest.filter(busy).sort((a, b) => rank(a) - rank(b)),
    recent: newest.filter((t) => !busy(t) && t.state !== 'settled'),
    settled: newest.filter((t) => !busy(t) && t.state === 'settled'),
  }
}
