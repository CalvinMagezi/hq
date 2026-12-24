import { useCallback } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { topicsApi, type Topic } from '~/lib/topicsApi'

/** What can change a topic's row: a topic event, a turn starting or ending in any chat, a helper, or a request answered. */
const EVENTS = ['topics:sync', 'turn_start', 'turn_end', 'helpers:change', 'inbox:change', 'notification:resolved'] as const
/** A fallback only: the socket says when something changed. */
const FALLBACK_MS = 60_000
const LIMIT = 100
const NONE: Topic[] = []

/** Every topic, and which of them have a chat of their own, kept current. One copy, shared by the page and the dot on the bar. */
export function useTopicList(enabled: boolean): { topics: Topic[] | undefined; chats: Topic[]; failed: boolean; retry: () => void } {
  const all = useQuery({ queryKey: ['topic-list'], queryFn: () => topicsApi.list({ state: 'all', limit: LIMIT }), enabled, refetchInterval: FALLBACK_MS, retry: false })
  const chats = useQuery({ queryKey: ['topic-chats'], queryFn: () => topicsApi.chats(), enabled, refetchInterval: FALLBACK_MS, retry: false })
  const readAll = all.refetch
  const readChats = chats.refetch
  const refresh = useCallback(() => {
    if (!enabled) return
    void readAll()
    void readChats()
  }, [enabled, readAll, readChats])
  useRefreshOn(EVENTS, refresh)
  return { topics: all.data, chats: chats.data ?? NONE, failed: all.isError, retry: refresh }
}
