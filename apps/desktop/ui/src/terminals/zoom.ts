// Text size for every terminal at once: Cmd + and Cmd - step it, Cmd 0 goes back, and it is remembered.
// It is added to the size the look gives (the built-in one or a desktop mod's), so a mod's own size stays the base.

const KEY = 'hq.terminal.zoom'
export const MIN_STEP = -4
export const MAX_STEP = 14

/** Steps (points) kept inside what stays readable and fits a window. */
export function clampStep(step: number): number {
  return Math.max(MIN_STEP, Math.min(MAX_STEP, Math.round(step)))
}

/** What a key does to the size: `+1`, `-1`, `0` for back to normal, `null` for any other key. */
export function zoomKey(e: { type: string; key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean }): 1 | -1 | 0 | null {
  if (e.type !== 'keydown' || !e.metaKey || e.ctrlKey || e.altKey) return null
  if (e.key === '=' || e.key === '+') return 1
  if (e.key === '-' || e.key === '_') return -1
  if (e.key === '0') return 0
  return null
}

export function loadStep(store: Pick<Storage, 'getItem'>): number {
  const n = Number(store.getItem(KEY))
  return Number.isFinite(n) ? clampStep(n) : 0
}

export function saveStep(store: Pick<Storage, 'setItem'>, step: number): void {
  store.setItem(KEY, String(clampStep(step)))
}
