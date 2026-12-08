// How wide the sidebar is and how it is dragged. The numbers are the shell's too (`workspace.rs`
// in hq-desktop has a test that reads them from here).
export const DEFAULT = 232
export const MIN = 180
export const MAX = 420
export const RAIL = 52
/** Dragging narrower than this lets go of the open sidebar and folds it to the rail. */
export const SNAP = 140

const KEY = 'hq.sidebar'

export interface Side {
  /** The width when open, kept while folded so opening again goes back to it. */
  width: number
  collapsed: boolean
}

export function clamp(width: number): number {
  if (!Number.isFinite(width)) return DEFAULT
  return Math.round(Math.min(MAX, Math.max(MIN, width)))
}

/** The pixels the sidebar takes up. */
export function shown(side: Side): number {
  return side.collapsed ? RAIL : side.width
}

/** Where a drag leaves the sidebar: `from` is what it showed when the drag began, `dx` how far the
 * pointer went right. Past the snap point it folds; from the rail it opens again the same way. */
export function dragged(side: Side, dx: number): Side {
  const raw = shown(side) + dx
  if (raw < SNAP) return { width: side.width, collapsed: true }
  return { width: clamp(raw), collapsed: false }
}

export function toggled(side: Side): Side {
  return { ...side, collapsed: !side.collapsed }
}

export function parse(text: string | null | undefined): Side {
  try {
    const v = JSON.parse(text ?? '') as Partial<Side>
    return { width: clamp(typeof v.width === 'number' ? v.width : DEFAULT), collapsed: v.collapsed === true }
  } catch {
    return { width: DEFAULT, collapsed: false }
  }
}

export function load(store: Pick<Storage, 'getItem'>): Side {
  try {
    return parse(store.getItem(KEY))
  } catch {
    return parse(null)
  }
}

export function save(store: Pick<Storage, 'setItem'>, side: Side): void {
  try {
    store.setItem(KEY, JSON.stringify(side))
  } catch {
    // Storage may be full or off; the sidebar then starts at its usual width next time.
  }
}
