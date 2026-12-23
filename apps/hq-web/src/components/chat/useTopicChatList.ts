import { useCallback } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { topicsApi, type Topic } from '~/lib/topicsApi'

/** What can change a topic chat's dot: a topic event, a turn starting or ending in any chat, or a request answered. */
const EVENTS = ['topics:sync', 'turn_start', 'turn_end', 'inbox:change', 'notification:resolved'] as const
/** A fallback only: the socket says when something changed. */
const FALLBACK_MS = 60_000
const NONE: Topic[] = []

/** The topics that have a chat of their own, kept current. */
export function useTopicChatList(enabled: boolean): Topic[] {
  const { data, refetch } = useQuery({ queryKey: ['topic-chats'], queryFn: () => topicsApi.chats(), enabled, refetchInterval: FALLBACK_MS, retry: false })
  const refresh = useCallback(() => {
    if (enabled) void refetch()
  }, [enabled, refetch])
  useRefreshOn(EVENTS, refresh)
  return enabled ? (data ?? NONE) : NONE
}
