import { useEffect, useState } from 'react'
import { MIN_SEARCH_CHARS, searchThreads, type MessageHit } from '~/lib/threadSearchApi'
import { useQuery } from '@tanstack/react-query'

/** Wait for a pause in typing before asking HQ. */
const DEBOUNCE_MS = 200
const KEEP_MS = 60_000

/** What was said inside topics that holds the words, wherever it was written: in a topic's own chat or in the main one. */
export function useSaidInTopics(query: string): { asked: boolean; working: boolean; failed: boolean; partial: boolean; hits: MessageHit[] } {
  const words = query.trim()
  const asked = words.length >= MIN_SEARCH_CHARS
  const [settled, setSettled] = useState('')
  useEffect(() => {
    const timer = setTimeout(() => setSettled(words), DEBOUNCE_MS)
    return () => clearTimeout(timer)
  }, [words])
  const found = useQuery({
    queryKey: ['topics-said', settled],
    queryFn: () => searchThreads(settled, { inTopics: true }),
    enabled: asked && settled.length >= MIN_SEARCH_CHARS,
    staleTime: KEEP_MS,
    retry: false,
    // The last answer stays while the next is fetched: a list that blanks at every pause flickers.
    placeholderData: (last) => last,
  })
  const hits = asked ? (found.data?.messages.filter((m) => m.topic) ?? []) : []
  return { asked, working: asked && (settled !== words || found.isFetching), failed: found.isError, partial: found.data?.partial === true, hits }
}
