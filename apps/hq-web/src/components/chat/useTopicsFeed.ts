import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useWS } from '~/context/WebSocketContext'
import { topicsApi, type TopicsConfig } from '~/lib/topicsApi'
import { EMPTY_FEED, isNewerRev, pendingTail, prependPage, refreshFeed, type Feed } from '~/lib/topicsFeed'
import type { ThreadMessage } from '~/store/threadStore'

/**
 * Whether topics are on, asked once per connection. Null data is an old server (404) and `enabled: false` is the owner's
 * switch: both mean no topic UI anywhere and the flat chat exactly as it was.
 */
export function useTopicsConfig(active: boolean): { config: TopicsConfig | null; on: boolean; failed: boolean; retry: () => void } {
  const { connected } = useWS()
  const q = useQuery({ queryKey: ['topics', 'config', connected], queryFn: topicsApi.config, enabled: active && connected, staleTime: Number.POSITIVE_INFINITY, retry: false })
  const config = q.data ?? null
  return { config, on: config?.enabled === true, failed: q.isError, retry: () => void q.refetch() }
}

/** The id of the newest saved message, so a new one (any device, any bot) triggers a refetch of the list. */
export const newestSaved = (messages: ThreadMessage[]): string => {
  for (let i = messages.length - 1; i >= 0; i--) {
    const id = messages[i].messageId
    if (!id.startsWith('local-') && !id.startsWith('streamed-')) return id
  }
  return ''
}

/**
 * The main chat as cards and messages (`view=topics`), kept current by `topics:sync`, reconnects and new messages. Does
 * nothing unless `on`. A failed fetch leaves the flat chat on screen: `feed` stays null.
 */
export function useTopicsFeed(threadId: string | null, on: boolean, stored: ThreadMessage[]) {
  const { subscribe, connected } = useWS()
  const [feed, setFeed] = useState<{ threadId: string; feed: Feed } | null>(null)
  const [loadingOlder, setLoadingOlder] = useState(false)
  const held = useRef<Feed | null>(null)
  const current = feed && feed.threadId === threadId ? feed.feed : null
  held.current = current
  const latest = newestSaved(stored)

  const refresh = useCallback(async () => {
    if (!threadId) return
    try {
      const next = await refreshFeed((a) => topicsApi.view(threadId, { before: a.before }), held.current)
      setFeed({ threadId, feed: next })
    } catch (err) {
      console.warn('useTopicsFeed: could not load the topics view, showing the flat chat', err)
      setFeed(null)
    }
  }, [threadId])

  // The first load, a reconnect, and a new saved message all refetch.
  useEffect(() => {
    if (on && threadId && connected) void refresh()
  }, [on, threadId, connected, latest, refresh])

  useEffect(() => {
    if (!on || !threadId) return
    return subscribe((msg) => {
      if (msg.type === 'topics:sync' && msg.thread_id === threadId && isNewerRev(held.current?.rev ?? 0, Number(msg.rev))) void refresh()
    })
  }, [on, threadId, subscribe, refresh])

  const loadOlder = useCallback(async () => {
    const f = held.current
    if (!threadId || !f?.older || loadingOlder) return
    setLoadingOlder(true)
    try {
      const page = await topicsApi.view(threadId, { before: f.older })
      setFeed((prev) => (prev && prev.threadId === threadId ? { threadId, feed: prependPage(prev.feed, page) } : prev))
    } catch (err) {
      console.warn('useTopicsFeed: could not load earlier items', err)
    } finally {
      setLoadingOlder(false)
    }
  }, [threadId, loadingOlder])

  // Only a view the server drew as topics replaces the flat list; a flat answer means nothing is folded.
  const live = on && current?.view === 'topics' ? current : null
  const tail = useMemo(() => (live ? pendingTail(live.items, stored) : []), [live, stored])
  return { feed: live ?? EMPTY_FEED, drawing: live !== null, tail, olderAvailable: !!live?.older, loadOlder, loadingOlder, refresh }
}
