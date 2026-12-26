// A page that fails tells your own HQ, which is how a release that broke something is noticed.
// What goes: the error's name and message (HQ takes quoted words out), the code file and line,
// and which screen (the first part of the address only, never a note's name). Nothing else.

import { hqFetch } from './hqAuth'
import { isStaleBuildError } from './staleBuild'

export interface Fault {
  kind: 'web_error'
  what: string
  place: string
  screen: string
}

/** A page stuck in a loop must not report without end. */
const MAX_PER_VISIT = 10
const MAX_TEXT = 200

/** The network, a request the page dropped itself, and browser noise: none of these is a fault in HQ. */
const NOT_A_FAULT = [
  /failed to fetch/i,
  /networkerror/i,
  /load failed/i,
  /abort(ed)?error/i,
  /operation was aborted/i,
  /^error: script error\.?$/i,
  /resizeobserver loop/i,
]

const FRAME = /([^\s()/@]+\.m?js):(\d+):(\d+)/

export function describeFault(error: unknown, pathname: string, at = ''): Fault | null {
  if (!(error instanceof Error)) return null
  // HQ answering no (a 4xx or 5xx) is said on the page already, and HQ counts its own failures.
  if (error.name === 'HqHttpError' || 'status' in error) return null
  if (isStaleBuildError(error)) return null
  const what = `${error.name}: ${error.message}`.slice(0, MAX_TEXT)
  if (NOT_A_FAULT.some((p) => p.test(what))) return null
  const stack = error.stack ?? ''
  // Another program's script in the page (an extension) is not HQ's.
  if (stack.includes('-extension://')) return null
  const frame = FRAME.exec(stack) ?? FRAME.exec(at)
  return {
    kind: 'web_error',
    what,
    place: frame ? `${frame[1]}:${frame[2]}:${frame[3]}` : '',
    screen: `/${pathname.split('/')[1] ?? ''}`,
  }
}

const sent = new Set<string>()

export function reportFault(error: unknown, at = ''): void {
  if (typeof window === 'undefined' || sent.size >= MAX_PER_VISIT) return
  const fault = describeFault(error, window.location.pathname, at)
  if (!fault) return
  const key = `${fault.what}|${fault.place}`
  if (sent.has(key)) return
  sent.add(key)
  // Best effort: a report that cannot be sent is dropped, and never becomes a fault of its own.
  void hqFetch('/api/faults', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ faults: [fault] }),
  }).catch(() => {})
}

let installed = false

export function installFaultReports(): void {
  if (installed || typeof window === 'undefined') return
  installed = true
  window.addEventListener('error', (e) => reportFault(e.error, `${e.filename}:${e.lineno}:${e.colno}`))
  window.addEventListener('unhandledrejection', (e) => reportFault(e.reason))
}
