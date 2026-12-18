// Rearranging what is on screen: which way a pane can move, where a terminal goes in the strip, and
// what it can be combined with. Pure, so the rules are tested without a window. The Rust side
// (`layout.rs`) makes the same moves; this only decides what to offer.
import { layoutOf } from './tree'
import type { Node, Space, Tab } from './types'

export type Side = 'left' | 'right' | 'up' | 'down'
export const SIDES: Side[] = ['left', 'right', 'up', 'down']

const EPS = 1e-3

/** The sides of `pane` that have another pane touching them, so a move there trades places with it. */
export function sidesWithNeighbour(root: Node, pane: string): Side[] {
  const all = layoutOf(root).panes
  const me = all.find((p) => p.id === pane)
  if (!me) return []
  const overlap = (a0: number, a1: number, b0: number, b1: number) => Math.min(a1, b1) - Math.max(a0, b0)
  return SIDES.filter((side) =>
    all.some((o) => {
      if (o.id === pane) return false
      const rows = overlap(me.y, me.y + me.h, o.y, o.y + o.h) > EPS
      const cols = overlap(me.x, me.x + me.w, o.x, o.x + o.w) > EPS
      if (side === 'left') return rows && Math.abs(o.x + o.w - me.x) < EPS
      if (side === 'right') return rows && Math.abs(o.x - (me.x + me.w)) < EPS
      if (side === 'up') return cols && Math.abs(o.y + o.h - me.y) < EPS
      return cols && Math.abs(o.y - (me.y + me.h)) < EPS
    }),
  )
}

/** The position a terminal takes when it moves one place left or right, `undefined` at the end of the strip. */
export function tabStep(space: Space, tab: string, forward: boolean): number | undefined {
  const at = space.tabs.findIndex((t) => t.id === tab)
  if (at < 0) return undefined
  const to = at + (forward ? 1 : -1)
  return to >= 0 && to < space.tabs.length ? to : undefined
}

/** The terminal the Combine key joins this one to: the one before it, or the one after for the first. */
export function mergePartner(space: Space, tab: string): Tab | undefined {
  const at = space.tabs.findIndex((t) => t.id === tab)
  if (at < 0 || space.tabs.length < 2) return undefined
  return space.tabs[at > 0 ? at - 1 : 1]
}
