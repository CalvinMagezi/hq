import { useQuery } from '@tanstack/react-query'
import { hqJson, HqHttpError } from './hqAuth'
import { useCatchUp, useRefreshOn } from './useRefreshOn'

/** Words HQ holds for a circle it just started. Only the facts about them, never the words. */
export interface KibiinaWordsWaiting {
  circle: string
  computer: string
  seconds_left: number
}

export const KIBIINA_WORDS_KEY = ['kibiina-words'] as const
export const KIBIINA_WORDS_PATH = '/api/kibiina/words'
/** A circle is started from an approval, so an answered card is the moment to look. */
const EVENTS = ['inbox:change', 'notification:resolved'] as const
const WAITING_POLL_MS = 20_000
const IDLE_POLL_MS = 180_000

export async function kibiinaWordsWaiting(): Promise<KibiinaWordsWaiting | null> {
  const res = await hqJson<{ waiting: KibiinaWordsWaiting | null }>(KIBIINA_WORDS_PATH)
  return res.waiting ?? null
}

/** The words themselves. The caller keeps them in component state and nowhere else. */
export async function showKibiinaWords(): Promise<string[]> {
  return (await hqJson<{ words: string[] }>(`${KIBIINA_WORDS_PATH}/show`, 'POST')).words
}

export async function forgetKibiinaWords(): Promise<void> {
  await hqJson(`${KIBIINA_WORDS_PATH}/done`, 'POST')
}

export function useKibiinaWords(enabled: boolean) {
  const query = useQuery({
    queryKey: KIBIINA_WORDS_KEY,
    queryFn: kibiinaWordsWaiting,
    enabled,
    // An HQ with no web sign-in refuses this every time, so it is not asked again.
    refetchInterval: (q) =>
      q.state.error instanceof HqHttpError ? false : q.state.data ? WAITING_POLL_MS : IDLE_POLL_MS,
    retry: false,
  })
  const { refetch } = query
  const again = () => {
    if (enabled) void refetch({ cancelRefetch: false })
  }
  useRefreshOn(EVENTS, again)
  useCatchUp(again)
  return query
}
