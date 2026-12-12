// Collapsible and vertically resizable sidebar sections (Floors, Desks, Desks HQ opened).
// Follows sidebar.ts: pure state transitions + safe localStorage persistence.

export type SectionId = 'spaces' | 'agents' | 'helpers'
export type SeparatorId = 'spaces-agents' | 'agents-helpers'

export const SECTION_IDS: readonly SectionId[] = ['spaces', 'agents', 'helpers']
export const STORAGE_KEY = 'hq.sidebar.sections'

/** Minimum expanded height per section so none can be dragged to nothing. */
export const MIN_HEIGHT: Record<SectionId, number> = {
  spaces: 72,
  agents: 64,
  helpers: 64,
}

/** Upper bound for stored custom heights so corrupt storage cannot create runaway values. */
export const MAX_HEIGHT = 2000

export interface SectionsState {
  collapsed: Record<SectionId, boolean>
  /** Custom pixel heights set by dragging a separator; null uses the default flex layout. */
  heights: Record<SectionId, number | null>
}

export interface VisibleSections {
  helpers: boolean
}

export interface SectionStyle {
  collapsed: boolean
  /** CSS flex shorthand override, or empty string for stylesheet default. */
  flex: string
  /** CSS max-height override, or empty string for stylesheet default. */
  maxHeight: string
}

export function defaultState(): SectionsState {
  return {
    collapsed: { spaces: false, agents: false, helpers: false },
    heights: { spaces: null, agents: null, helpers: null },
  }
}

export function clampHeight(id: SectionId, height: number): number | null {
  if (!Number.isFinite(height)) return null
  return Math.round(Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT[id], height)))
}

export function toggle(state: SectionsState, id: SectionId): SectionsState {
  return setCollapsed(state, id, !state.collapsed[id])
}

export function setCollapsed(state: SectionsState, id: SectionId, collapsed: boolean): SectionsState {
  if (state.collapsed[id] === collapsed) return state
  return {
    collapsed: { ...state.collapsed, [id]: collapsed },
    heights: { ...state.heights },
  }
}

export function resetHeights(state: SectionsState): SectionsState {
  return {
    collapsed: { ...state.collapsed },
    heights: { spaces: null, agents: null, helpers: null },
  }
}

/** Returns the pair of expanded, visible sections resized by dragging `boundary`, or null if none. */
export function dragTargets(
  state: SectionsState,
  boundary: SeparatorId,
  visible: VisibleSections,
): [SectionId, SectionId] | null {
  if (boundary === 'spaces-agents') {
    const above = state.collapsed.spaces ? null : 'spaces'
    const below = !state.collapsed.agents ? 'agents' : visible.helpers && !state.collapsed.helpers ? 'helpers' : null
    return above && below ? [above, below] : null
  }
  if (!visible.helpers) return null
  const above = !state.collapsed.agents ? 'agents' : !state.collapsed.spaces ? 'spaces' : null
  const below = state.collapsed.helpers ? null : 'helpers'
  return above && below ? [above, below] : null
}

/** Trades height between two adjacent expanded sections while keeping both at or above their minimums. */
export function resizePair(
  state: SectionsState,
  above: SectionId,
  below: SectionId,
  startAbove: number,
  startBelow: number,
  dy: number,
): SectionsState {
  if (!Number.isFinite(startAbove) || !Number.isFinite(startBelow) || !Number.isFinite(dy)) return state
  const total = startAbove + startBelow
  const minAbove = MIN_HEIGHT[above]
  const minBelow = MIN_HEIGHT[below]
  if (total < minAbove + minBelow) return state
  const nextAbove = Math.round(Math.min(total - minBelow, Math.max(minAbove, startAbove + dy)))
  const nextBelow = Math.round(total - nextAbove)
  return {
    collapsed: { ...state.collapsed },
    heights: { ...state.heights, [above]: nextAbove, [below]: nextBelow },
  }
}

/** Computes inline layout overrides per section; narrow rail mode ignores collapse and custom heights. */
export function layoutFor(
  state: SectionsState,
  visible: VisibleSections,
  rail: boolean,
): Record<SectionId, SectionStyle> {
  if (rail) {
    return {
      spaces: { collapsed: false, flex: '', maxHeight: '' },
      agents: { collapsed: false, flex: '', maxHeight: '' },
      helpers: { collapsed: false, flex: '', maxHeight: '' },
    }
  }
  const vis: SectionId[] = visible.helpers ? ['spaces', 'agents', 'helpers'] : ['spaces', 'agents']
  const open = vis.filter((id) => !state.collapsed[id])
  const anyCollapsed = vis.some((id) => state.collapsed[id])
  const lastOpen = open[open.length - 1]
  const out = {} as Record<SectionId, SectionStyle>
  for (const id of SECTION_IDS) {
    out[id] = styleFor(state, id, open.length, lastOpen, anyCollapsed)
  }
  return out
}

function styleFor(
  state: SectionsState,
  id: SectionId,
  openCount: number,
  lastOpen: SectionId | undefined,
  anyCollapsed: boolean,
): SectionStyle {
  if (state.collapsed[id]) return { collapsed: true, flex: '0 0 auto', maxHeight: 'none' }
  if (openCount === 1) return { collapsed: false, flex: '1 1 auto', maxHeight: 'none' }
  const custom = state.heights[id]
  if (custom !== null) {
    const grow = id === lastOpen ? 1 : 0
    return { collapsed: false, flex: `${grow} 1 ${custom}px`, maxHeight: 'none' }
  }
  if (anyCollapsed && id === lastOpen) return { collapsed: false, flex: '1 1 auto', maxHeight: 'none' }
  return { collapsed: false, flex: '', maxHeight: '' }
}

export function parse(text: string | null | undefined): SectionsState {
  const base = defaultState()
  try {
    const raw = JSON.parse(text ?? '') as {
      collapsed?: Partial<Record<SectionId, unknown>>
      heights?: Partial<Record<SectionId, unknown>>
    }
    if (!raw || typeof raw !== 'object') return base
    for (const id of SECTION_IDS) {
      base.collapsed[id] = raw.collapsed?.[id] === true
      const h = raw.heights?.[id]
      base.heights[id] = typeof h === 'number' ? clampHeight(id, h) : null
    }
    return base
  } catch {
    return base
  }
}

export function load(store: Pick<Storage, 'getItem'>): SectionsState {
  try {
    return parse(store.getItem(STORAGE_KEY))
  } catch {
    return defaultState()
  }
}

export function save(store: Pick<Storage, 'setItem'>, state: SectionsState): void {
  try {
    store.setItem(STORAGE_KEY, JSON.stringify(state))
  } catch {
    // Storage may be full or disabled; the sidebar then starts with default section layout next time.
  }
}
