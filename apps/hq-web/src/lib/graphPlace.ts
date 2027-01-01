// Where the person was in the graph when they opened something from it, so that coming back a
// moment later lands on the same spot. On the phone the page is made anew each time, so this is
// kept in the browser's storage. It holds an id and three numbers, no titles.

import type { Camera } from './graphDraw'

const KEY = 'hq-graph-place'
const FOR_MS = 10 * 60_000

export interface GraphPlace {
  id: string
  cam: Camera
}

export function keepPlace(place: GraphPlace, now = Date.now()): void {
  try {
    window.localStorage.setItem(KEY, JSON.stringify({ ...place, at: now }))
  } catch {
    // storage blocked: the graph opens fitted to the screen instead
  }
}

export function takePlace(now = Date.now()): GraphPlace | null {
  try {
    const raw = window.localStorage.getItem(KEY)
    if (!raw) return null
    const { id, cam, at } = JSON.parse(raw) as GraphPlace & { at: number }
    if (typeof id !== 'string' || !(now - at < FOR_MS) || ![cam?.x, cam?.y, cam?.k].every(Number.isFinite)) return null
    return { id, cam }
  } catch {
    return null
  }
}
