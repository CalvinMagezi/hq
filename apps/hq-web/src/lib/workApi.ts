// What is running beside the main chat (`GET /api/work`, docs/WORK_STREAMS.md): jobs sent while HQ was replying, and
// helpers at work.
import { useQuery } from '@tanstack/react-query'
import { t } from '~/strings'
import { hqJson } from '~/lib/hqAuth'
import { agentName, computerInSentence, OWN_AGENT } from '~/lib/names'
import { liveText, stepText, toStepWords, type StepWords } from '~/lib/stepText'
import { parseSqliteUtc } from '~/lib/tasksApi'

export interface WorkItem {
  kind: 'job' | 'helper'
  id: string
  /** Stopped until the owner answers. */
  waiting: boolean
  /** A helper at its own prompt with nothing running just now. */
  idle: boolean
  /** Empty for a helper nobody named. */
  title: string
  since: string
  now?: StepWords
  last?: StepWords
  /** A job's latest steps, oldest first. */
  steps: { words: StepWords; done: boolean }[]
  onHelper: boolean
  agent: string
  host: string
}

const text = (v: unknown) => (typeof v === 'string' ? v : '')

const toSteps = (raw: unknown): WorkItem['steps'] =>
  (Array.isArray(raw) ? raw : []).flatMap((s: Record<string, unknown>) => {
    const words = toStepWords(s?.words)
    return words ? [{ words, done: s.done === true }] : []
  })

/** Anything without an id or of a kind this app does not know is left out. */
export function toWorkItems(raw: unknown): WorkItem[] {
  const items = (raw as { items?: unknown })?.items
  if (!Array.isArray(items)) return []
  return items.flatMap((r: Record<string, unknown>) => {
    const kind = r?.kind === 'job' || r?.kind === 'helper' ? r.kind : null
    const id = text(r?.id)
    if (!kind || !id) return []
    return [{ kind, id, waiting: r.state === 'waiting', idle: r.state === 'idle', title: text(r.title), since: text(r.since), now: toStepWords(r.now), last: toStepWords(r.last), steps: toSteps(r.steps), onHelper: r.on_helper === true, agent: text(r.agent), host: text(r.host) }]
  })
}

export const workTitle = (item: WorkItem) => item.title || t('work_helper_unnamed', { agent: agentName(item.agent) })

/** What it is doing: the step running now, else the one just done, else that it is at work. */
export function workDoing(item: WorkItem): string {
  if (item.waiting) return t('work_waiting')
  if (item.idle) return t('work_idle')
  if (item.onHelper) return t('work_on_helper')
  if (item.now) return liveText(item.now)
  return item.last ? stepText(item.last) : t('work_working')
}

/** Who runs it and for how long: "Your job, 8 min". */
export function workWho(item: WorkItem, nowMs: number = Date.now()): string {
  const who = item.kind === 'job' ? t('work_your_job')
    : item.agent === OWN_AGENT ? t('work_helper_own')
    : t('work_helper_on', { agent: agentName(item.agent), place: computerInSentence(item.host) })
  const mins = Math.round((nowMs - parseSqliteUtc(item.since).getTime()) / 60_000)
  if (!Number.isFinite(mins)) return who
  const time = mins < 1 ? t('age_just_now') : mins < 60 ? t('helpers_span_min', { n: mins }) : t('helpers_span_hour', { n: Math.floor(mins / 60) })
  return t('work_who_since', { who, time })
}

/** Read often while the Work screen is up, now and then for the count on the bar. */
export function useWork(looking: boolean, enabled = true) {
  return useQuery({
    queryKey: ['work'],
    queryFn: async () => toWorkItems(await hqJson<unknown>('/api/work')),
    refetchInterval: looking ? 3_000 : 15_000,
    enabled,
    retry: false,
  })
}
