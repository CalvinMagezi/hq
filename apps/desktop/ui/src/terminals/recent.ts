// The folders opened before, newest first, so the new-space picker can offer them again. Kept in the
// page's own storage on this computer, nothing else.
const KEY = 'hq.recent'
const MAX = 8

export function remember(list: string[], folder: string): string[] {
  return [folder, ...list.filter((f) => f !== folder)].slice(0, MAX)
}

/** What to offer: the remembered folders that are not open in a space now. */
export function offer(list: string[], open: string[]): string[] {
  return list.filter((f) => !open.includes(f))
}

export function load(store: Pick<Storage, 'getItem'>): string[] {
  try {
    const v = JSON.parse(store.getItem(KEY) ?? '[]')
    return Array.isArray(v) ? v.filter((f): f is string => typeof f === 'string' && f.startsWith('/')).slice(0, MAX) : []
  } catch {
    return []
  }
}

export function save(store: Pick<Storage, 'setItem'>, list: string[]): void {
  try {
    store.setItem(KEY, JSON.stringify(list))
  } catch {
    // Storage may be off; the picker then just has no recents.
  }
}
