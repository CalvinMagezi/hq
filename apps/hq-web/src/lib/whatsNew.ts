// What's new: the list of changes a build carries, `/whats-new.json` in the web build the release workflow
// writes (scripts/release/whats_new.py, docs/WHATS_NEW.md). The phone reads the same file. Everything in it
// came from people and models, so it is checked here and only ever shown as plain text.

export type WhatsNewArea = 'phone' | 'desktop' | 'engine' | 'hq'

export interface WhatsNewEntry {
  area: WhatsNewArea
  text: string
  pr?: number
}

export interface WhatsNewRelease {
  build: number
  date: string
  entries: WhatsNewEntry[]
}

export interface WhatsNewDoc {
  /** The build this copy of HQ is. */
  build: number
  /** Newest first. */
  releases: WhatsNewRelease[]
}

export const WHATS_NEW_URL = '/whats-new.json'
const SEEN_KEY = 'hq-whats-new-seen'
/** The popup lists this many lines; the rest are one tap away in Settings. */
export const POPUP_LINES = 20
const MAX_LINE = 240
export const AREA_ORDER: WhatsNewArea[] = ['phone', 'desktop', 'engine', 'hq']

const isArea = (a: unknown): a is WhatsNewArea => typeof a === 'string' && (AREA_ORDER as string[]).includes(a)

/** The file as the page may trust it: a bad shape is `null`, and a bad line or release is left out. */
export function parseWhatsNew(raw: unknown): WhatsNewDoc | null {
  const o = raw as { schema?: unknown; build?: unknown; releases?: unknown } | null
  if (!o || typeof o !== 'object' || o.schema !== 1 || !Number.isInteger(o.build) || !Array.isArray(o.releases)) return null
  const releases: WhatsNewRelease[] = []
  for (const r of o.releases as Array<Record<string, unknown>>) {
    if (!r || !Number.isInteger(r.build) || !Array.isArray(r.entries)) continue
    const entries: WhatsNewEntry[] = []
    for (const e of r.entries as Array<Record<string, unknown>>) {
      if (!e || !isArea(e.area) || typeof e.text !== 'string' || !e.text.trim()) continue
      const entry: WhatsNewEntry = { area: e.area, text: e.text.trim().slice(0, MAX_LINE) }
      if (Number.isInteger(e.pr)) entry.pr = e.pr as number
      entries.push(entry)
    }
    releases.push({ build: r.build as number, date: typeof r.date === 'string' ? r.date : '', entries })
  }
  return { build: o.build as number, releases }
}

/** The file of this HQ, or `null` when it has none (a build made by hand), cannot be read, or is not the file (the app answers every unknown address with its own page). */
export async function fetchWhatsNew(signal?: AbortSignal): Promise<WhatsNewDoc | null> {
  try {
    const res = await fetch(WHATS_NEW_URL, { cache: 'no-store', signal })
    if (!res.ok) return null
    return parseWhatsNew(await res.json())
  } catch {
    return null
  }
}

/** The releases newer than the last build whose list the person closed, newest first, without the empty ones. */
export function unseenReleases(doc: WhatsNewDoc, seen: number | null): WhatsNewRelease[] {
  if (seen === null) return []
  return doc.releases.filter((r) => r.build > seen && r.entries.length > 0)
}

/**
 * The headings in the order the reader cares about: the phone first, except inside the desktop app (it marks
 * its window `data-hq-shell="desktop"`, crates/hq-desktop/src/window.rs), where its own lines come first.
 */
export function areaOrder(inDesktopApp: boolean = typeof document !== 'undefined' && document.documentElement.dataset.hqShell === 'desktop'): WhatsNewArea[] {
  return inDesktopApp ? ['desktop', 'phone', 'engine', 'hq'] : AREA_ORDER
}

/** Lines of several releases as one list per area, in the order phone, desktop, engine, HQ (desktop first in the desktop app); a line said twice is said once. */
export function groupByArea(releases: WhatsNewRelease[], order: WhatsNewArea[] = areaOrder()): Array<{ area: WhatsNewArea; lines: WhatsNewEntry[] }> {
  const seen = new Set<string>()
  const by = new Map<WhatsNewArea, WhatsNewEntry[]>()
  for (const r of releases) {
    for (const e of r.entries) {
      const key = e.text.toLowerCase()
      if (seen.has(key)) continue
      seen.add(key)
      by.set(e.area, [...(by.get(e.area) ?? []), e])
    }
  }
  return order.filter((a) => by.has(a)).map((area) => ({ area, lines: by.get(area) ?? [] }))
}

/** Keeps the first `max` lines of the grouped list and says how many were left out. */
export function limitLines(groups: ReturnType<typeof groupByArea>, max: number) {
  let room = max
  let left = 0
  const kept: typeof groups = []
  for (const g of groups) {
    const lines = g.lines.slice(0, Math.max(room, 0))
    room -= lines.length
    left += g.lines.length - lines.length
    if (lines.length > 0) kept.push({ area: g.area, lines })
  }
  return { groups: kept, left }
}

export function readSeen(storage: Pick<Storage, 'getItem'> = localStorage): number | null {
  try {
    const n = Number(storage.getItem(SEEN_KEY))
    return Number.isInteger(n) && n > 0 ? n : null
  } catch {
    return null
  }
}

export function writeSeen(build: number, storage: Pick<Storage, 'setItem'> = localStorage) {
  try {
    storage.setItem(SEEN_KEY, String(build))
  } catch {
    // A browser that keeps nothing shows the list once per visit, which is the safe way to fail.
  }
}

/**
 * What to show on open. The first time this feature runs on a browser there is nothing to compare with, so
 * it records the build and shows nothing (the list is still under Settings). A build older than the one
 * recorded (HQ was rolled back) records the older build, so the next update is shown again.
 */
export function popupOnOpen(doc: WhatsNewDoc, seen: number | null): { show: WhatsNewRelease[]; record: number | null } {
  if (seen === null || seen > doc.build) return { show: [], record: doc.build }
  return { show: unseenReleases(doc, seen), record: null }
}
