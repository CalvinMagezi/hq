// Data used by HQ in this browser this month (B17). The counting itself is in dataUsage.ts; the
// counter starts over on the 1st, in the display zone.

import { deviceTimeZone, readClockZone } from './clock'

const KEY = 'hq.dataUsed'

/** Bytes counted since the last write to storage (see `countBytes` in dataUsage.ts). */
let held = 0

/** Keeps `bytes` in memory until `takeHeldBytes`; `readDataUsed` already counts them. */
export function holdBytes(bytes: number) {
  held += bytes
}

/** Hands over what `holdBytes` kept, and starts again from zero. */
export function takeHeldBytes(): number {
  const n = held
  held = 0
  return n
}

interface Counter {
  month: string
  bytes: number
}

const formats = new Map<string, Intl.DateTimeFormat>()

/** Building an Intl formatter costs far more than using one, and this runs for every counted frame. */
function monthFormat(zone: string): Intl.DateTimeFormat {
  let f = formats.get(zone)
  if (!f) {
    f = new Intl.DateTimeFormat('en-GB', { timeZone: zone, year: 'numeric', month: '2-digit' })
    formats.set(zone, f)
  }
  return f
}

/** "2026-11" for `now` in `zone`. */
export function monthKey(now: Date, zone: string): string {
  const parts = monthFormat(zone).formatToParts(now)
  const get = (type: string) => parts.find((p) => p.type === type)?.value ?? ''
  return `${get('year')}-${get('month')}`
}

function thisMonth(now = new Date()): string {
  return monthKey(now, readClockZone() || deviceTimeZone())
}

/** What storage holds: a counter from an earlier month counts as zero. */
function storedDataUsed(now: Date): number {
  try {
    const c = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Counter | null
    return c && c.month === thisMonth(now) ? c.bytes : 0
  } catch {
    return 0
  }
}

/** Bytes used this month, including those still waiting to be written. */
export function readDataUsed(now = new Date()): number {
  return storedDataUsed(now) + held
}

export function addDataUsed(bytes: number, now = new Date()) {
  if (!(bytes > 0)) return
  try {
    localStorage.setItem(KEY, JSON.stringify({ month: thisMonth(now), bytes: storedDataUsed(now) + bytes }))
  } catch {
    // Storage can be blocked; the number then only reads zero.
  }
}
