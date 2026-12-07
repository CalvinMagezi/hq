// Where each pane and divider of a tab goes. Pure: the page only places boxes where this says.
import type { Dir, Node, Space, Tab } from './types'

export interface Box {
  x: number
  y: number
  w: number
  h: number
}

export interface PaneBox extends Box {
  id: string
}

export interface Divider extends Box {
  split: string
  dir: Dir
  /** The box the split divides, to turn a pointer position into a ratio. */
  parent: Box
}

/** Thickness of a divider, as a fraction of its parent box's width or height. */
export const DIVIDER = 0

export function layoutOf(node: Node, box: Box = { x: 0, y: 0, w: 1, h: 1 }): { panes: PaneBox[]; dividers: Divider[] } {
  if (node.kind === 'pane') return { panes: [{ id: node.id, ...box }], dividers: [] }
  const right = node.dir === 'right'
  const first: Box = right ? { x: box.x, y: box.y, w: box.w * node.ratio, h: box.h } : { x: box.x, y: box.y, w: box.w, h: box.h * node.ratio }
  const second: Box = right
    ? { x: box.x + first.w, y: box.y, w: box.w - first.w, h: box.h }
    : { x: box.x, y: box.y + first.h, w: box.w, h: box.h - first.h }
  const a = layoutOf(node.a, first)
  const b = layoutOf(node.b, second)
  const line: Box = right ? { x: second.x, y: box.y, w: 0, h: box.h } : { x: box.x, y: second.y, w: box.w, h: 0 }
  return {
    panes: [...a.panes, ...b.panes],
    dividers: [...a.dividers, { split: node.id, dir: node.dir, parent: box, ...line }, ...b.dividers],
  }
}

/** The ratio a pointer at `at` (a fraction of the whole stage) gives a divider, kept inside 0.1 to 0.9. */
export function ratioAt(divider: Divider, at: { x: number; y: number }): number {
  const p = divider.dir === 'right' ? (at.x - divider.parent.x) / divider.parent.w : (at.y - divider.parent.y) / divider.parent.h
  return Math.min(0.9, Math.max(0.1, p))
}

export function panesOf(node: Node): string[] {
  return node.kind === 'pane' ? [node.id] : [...panesOf(node.a), ...panesOf(node.b)]
}

export function activeSpace(layout: { spaces: Space[]; active?: string }): Space | undefined {
  return layout.spaces.find((s) => s.id === layout.active) ?? layout.spaces[0]
}

export function activeTab(space: Space | undefined): Tab | undefined {
  return space?.tabs.find((t) => t.id === space.active_tab) ?? space?.tabs[0]
}

/** The tab Cmd+n picks: the n-th, and 9 means the last, as in browsers. */
export function tabForNumber(space: Space, n: number): Tab | undefined {
  if (n === 9) return space.tabs[space.tabs.length - 1]
  return space.tabs[n - 1]
}

/** The neighbour of `current` in a list, wrapping round; `undefined` for a list without it. */
export function around<T extends { id: string }>(items: T[], current: string, forward: boolean): T | undefined {
  const at = items.findIndex((i) => i.id === current)
  if (at < 0 || items.length === 0) return undefined
  return items[(at + (forward ? 1 : items.length - 1)) % items.length]
}
