// A dashboard's numbers come from HQ, the one engine (`GET /api/suite/tile` and `/plot`), so the page, the chat and the
// exported file show the same figure. The browser's own reading (dashQuery.ts) is kept only as the offline fallback and is
// always labelled approximate.
import { useEffect, useState } from 'react'
import { HqHttpError, hqJson } from './hqAuth'
import type { Series, ViewFilter } from './dashQuery'

/** What HQ answers for a tile: the number already formatted. */
export interface ServedTile {
  label: string
  text: string
  cells: number
}

/** What HQ answers for a plot: the chart in the format the phone and the web draw. */
export interface ServedPlot {
  type: string
  title?: string
  labels: string[]
  series: Series[]
}

/** Which block to ask about: its place among the note's tiles or among its plots, counted from 0. */
export interface ShapeAsk {
  path: string
  kind: 'tile' | 'plot'
  index: number
  filters: ViewFilter[]
}

export type Served<T> =
  | { state: 'loading' }
  | { state: 'ok'; data: T }
  /** HQ read the block and says why it cannot be drawn. The sentence is HQ's, the same one the exported file gets. */
  | { state: 'refused'; message: string }
  /** HQ could not be asked (offline, no saved copy, a note not yet saved): the browser's own reading stands in. */
  | { state: 'offline' }

const UNPROCESSABLE = 422

/** The request for one block. Dropdown choices travel as a JSON list of [column, value]. */
export function shapeUrl(ask: ShapeAsk): string {
  const q = new URLSearchParams({ path: ask.path, index: String(ask.index) })
  if (ask.filters.length > 0) q.set('filters', JSON.stringify(ask.filters.map((f) => [f.column, f.value])))
  return `/api/suite/${ask.kind}?${q.toString()}`
}

/** HQ answered 422 with a sentence: show it. Any other failure means HQ was not asked, so the browser steps in. */
export function servedFrom(error: unknown): Served<never> {
  if (error instanceof HqHttpError && error.status === UNPROCESSABLE) return { state: 'refused', message: error.message }
  return { state: 'offline' }
}

/**
 * The answer for one block, asked again whenever the block, the dropdowns or the saved note change. `ask` is null when
 * HQ's copy of the note may not be what is on screen (an edit is being saved or waits to be sent, or the note has no
 * path): that reads as `offline` and the caller shows the approximate figure.
 */
export function useServed<T>(ask: ShapeAsk | null, fingerprint: string): Served<T> {
  const [got, setGot] = useState<{ key: string; value: Served<T> } | null>(null)
  const url = ask ? shapeUrl(ask) : null
  const key = url ? `${url}#${fingerprint}` : ''
  useEffect(() => {
    if (!url) return
    let live = true
    hqJson<T>(url)
      .then((data) => live && setGot({ key, value: { state: 'ok', data } }))
      .catch((e: unknown) => live && setGot({ key, value: servedFrom(e) }))
    return () => {
      live = false
    }
  }, [url, key])
  if (!url) return { state: 'offline' }
  // An answer for an earlier question (another dropdown, an older save) is not this block's answer.
  return got && got.key === key ? got.value : { state: 'loading' }
}

/**
 * HQ counts blocks it can read, the page counts every one it sees, so a block HQ skipped would shift the numbers.
 * An answer that is not about this block (another label, another type or title) is treated as no answer.
 */
export function tileIsThis(served: ServedTile, attrs: Record<string, string>): boolean {
  return served.label === (attrs.label ?? attrs.fn ?? 'sum')
}
export function plotIsThis(served: ServedPlot, attrs: Record<string, string>): boolean {
  return served.type === attrs.type && (served.title ?? '') === (attrs.title ?? '')
}
