import { useCallback } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useCatchUp, useRefreshOn } from '~/lib/useRefreshOn'
import { topicsApi, type Topic } from '~/lib/topicsApi'

/** What can change a topic's row: a topic event, a turn starting or ending in any chat, a helper, or a request answered. */
const EVENTS = ['topics:sync', 'turn_start', 'turn_end', 'helpers:change', 'inbox:change', 'notification:resolved'] as const
/** A fallback only: the socket says when something changed. */
const FALLBACK_MS = 60_000
const LIMIT = 100

/** Every topic, each with its own chat when it has one, kept current. One copy, shared by the page and the mark on the bar. */
export function useTopicList(enabled: boolean): { topics: Topic[] | undefined; failed: boolean; retry: () => void } {
  const all = useQuery({ queryKey: ['topic-list'], queryFn: () => topicsApi.list({ state: 'all', limit: LIMIT }), enabled, refetchInterval: FALLBACK_MS, retry: false })
  const read = all.refetch
  const refresh = useCallback(() => {
    if (enabled) void read()
  }, [enabled, read])
  useRefreshOn(EVENTS, refresh)
  // Events sent while the socket was down are gone, so a reconnect looks once.
  useCatchUp(refresh)
  return { topics: all.data, failed: all.isError, retry: refresh }
}
