// What HQ is watching and running by itself (`GET /api/watching`): watches, pull request checks, routines and the
// timed watches of a Telegram or Discord chat.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { t } from '~/strings'
import { hqFetch, hqJson } from '~/lib/hqAuth'

export interface Watched {
  source: 'watch' | 'pull_requests' | 'routine' | 'chat_watch'
  id: string
  title: string
  about: string
  everyMinutes?: number
  last?: string
  until?: string
  problem?: string
}

const SOURCES: Watched['source'][] = ['watch', 'pull_requests', 'routine', 'chat_watch']

const text = (v: unknown) => (typeof v === 'string' ? v : '')

/** Anything without an id or from a source this app does not know is left out. */
export function toWatched(raw: unknown): Watched[] {
  const items = (raw as { items?: unknown })?.items
  if (!Array.isArray(items)) return []
  return items.flatMap((r: Record<string, unknown>) => {
    const source = SOURCES.find((s) => s === r?.source)
    const id = text(r?.id)
    if (!source || !id) return []
    return [{ source, id, title: text(r.title), about: text(r.about), everyMinutes: typeof r.every_minutes === 'number' ? r.every_minutes : undefined, last: text(r.last) || undefined, until: text(r.until) || undefined, problem: text(r.problem) || undefined }]
  })
}

/** What it waits for, or when it runs. */
export function watchedAbout(item: Watched): string {
  if (!item.about) return ''
  if (item.source === 'watch') return t('work_watch_until_found', { what: item.about })
  if (item.source === 'routine') return t('work_watch_runs', { when: item.about })
  return item.about
}

/** How often it looks, when it last found something and when it ends, in one line. */
export function watchedWhen(item: Watched): string {
  const parts: string[] = []
  const every = item.everyMinutes
  if (every) parts.push(every >= 120 ? t('work_watch_every_hour', { n: Math.round(every / 60) }) : t('work_watch_every_min', { n: every }))
  if (item.last) parts.push(t(item.source === 'routine' ? 'work_watch_ran' : 'work_watch_found', { time: item.last }))
  if (item.until) parts.push(t('work_watch_ends', { time: item.until }))
  return parts.join(' · ')
}

export function useWatching() {
  return useQuery({
    queryKey: ['watching'],
    queryFn: async () => toWatched(await hqJson<unknown>('/api/watching')),
    refetchInterval: 15_000,
    retry: false,
  })
}

export function useStopWatched() {
  const client = useQueryClient()
  return async (item: Watched): Promise<boolean> => {
    try {
      const reply = await hqFetch(`/api/watching/${item.source}/${encodeURIComponent(item.id)}/stop`, { method: 'POST' })
      return reply.ok
    } catch {
      return false
    } finally {
      await client.invalidateQueries({ queryKey: ['watching'] })
    }
  }
}
