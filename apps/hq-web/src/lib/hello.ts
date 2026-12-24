// `GET /api/hello`: which HQ answers, and whether it is still starting (crates/hq-web/src/hello.rs).
// Open without a sign-in, so it also tells a signed-out browser which HQ's saved copy is its own.

import { noteHqId } from './savedCopy'
import { takeEarlyHello } from './earlyHello'

export interface StartStep {
  /** 1-based. */
  step: number
  steps: number
  step_name: string
  /** Unix seconds. */
  started_at: number
}

export interface Hello {
  hq_id: string
  edition: 'full' | 'lite' | 'mobile' | string
  version: string
  min_client: number
  /** HQ's own IANA zone, or null when the host will not say. */
  tz?: string | null
  tz_offset_minutes?: number
  starting: StartStep | null
}

export const HELLO_URL = '/api/hello'
/** HQ Hub's proxy marks its own 502 when the HQ behind it is gone (crates/hq-desktop/src/proxy.rs). */
const UPSTREAM_GONE = { header: 'x-hq-proxy', value: 'upstream-gone' }
/** The same 502 when the person stopped HQ from HQ Hub on purpose. */
const YOU_STOPPED = 'stopped'

let upstreamGone = false
let youStopped = false

/** Whether the last hello came back from HQ Hub saying the HQ behind it is gone. */
export function helloUpstreamGone(): boolean {
  return upstreamGone
}

/** Whether the last hello came back from HQ Hub saying the person stopped HQ themselves. */
export function helloYouStopped(): boolean {
  return youStopped
}

export function isHello(v: unknown): v is Hello {
  const h = v as Partial<Hello> | null
  return !!h && typeof h.hq_id === 'string' && h.hq_id.length > 0 && typeof h.version === 'string'
}

let inflight: Promise<Hello | null> | null = null

/**
 * How long the answer to the page's own first hello serves the readers that start with the page. They ask as
 * the page wakes up, a moment after that answer landed, and each asked again.
 */
const START_ANSWER_MS = 3_000
let startAnswer: { hello: Hello; at: number } | null = null

function freshStartAnswer(): Hello | null {
  if (startAnswer && Date.now() - startAnswer.at < START_ANSWER_MS) return startAnswer.hello
  startAnswer = null
  return null
}

/**
 * One hello. Resolves null when HQ did not answer with one (down, a proxy page, a timeout). Callers
 * that ask while a hello is already on its way share it: at start-up the saved copy, the connection
 * poll and the root all asked at once, three round trips (each one a trip to the phone) for one answer.
 * A caller whose signal aborts stops waiting and gets null; the shared request carries on for the others.
 */
export function fetchHello(signal?: AbortSignal): Promise<Hello | null> {
  if (signal?.aborted) return Promise.resolve(null)
  const start = freshStartAnswer()
  if (start) return Promise.resolve(start)
  inflight ??= askHello().finally(() => {
    inflight = null
  })
  const shared = inflight
  if (!signal) return shared
  return new Promise((resolve) => {
    const stop = () => resolve(null)
    signal.addEventListener('abort', stop, { once: true })
    void shared.then((hello) => {
      signal.removeEventListener('abort', stop)
      resolve(hello)
    })
  })
}

async function askHello(): Promise<Hello | null> {
  try {
    // The page's own first hello left from its head and may be answered already; one that failed is asked again.
    const early = takeEarlyHello()
    const first = (await early?.catch(() => null)) ?? null
    const res = first ?? (await fetch(HELLO_URL, { cache: 'no-store' }))
    const mark = res.headers.get(UPSTREAM_GONE.header)
    youStopped = mark === YOU_STOPPED
    upstreamGone = mark === UPSTREAM_GONE.value || youStopped
    if (!res.ok) return null
    const body: unknown = await res.json()
    if (!isHello(body)) return null
    // Every hello tells the saved copy which HQ it belongs to; a different HQ reloads the page.
    noteHqId(body.hq_id)
    // An HQ still starting is asked every second, so that answer is never kept.
    if (first && !body.starting) startAnswer = { hello: body, at: Date.now() }
    return body
  } catch {
    return null
  }
}

/** Seconds HQ has been starting, from its own clock reading; never negative. */
export function startingSeconds(step: StartStep, nowMs: number): number {
  return Math.max(0, Math.floor(nowMs / 1000 - step.started_at))
}
