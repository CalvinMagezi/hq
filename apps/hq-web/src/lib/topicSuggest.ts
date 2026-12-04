// "Not now" on a fold suggestion is remembered per topic on this device, so HQ does not ask about the same subject twice.
// It lives in this browser's own storage and goes nowhere else.

const KEY = 'hq-topic-suggest-no'
/** Enough to remember a long while, small enough to stay a few kilobytes. */
const KEEP = 200

/** The same name in a different case or with stray spaces is the same subject. */
export const suggestionKey = (name: string): string => name.trim().toLowerCase().replace(/\s+/g, ' ')

function read(): string[] {
  try {
    const raw = window.localStorage.getItem(KEY)
    const list: unknown = raw === null ? [] : JSON.parse(raw)
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === 'string') : []
  } catch {
    return []
  }
}

/** Whether the person already said "Not now" to this subject on this device. */
export const declined = (name: string): boolean => read().includes(suggestionKey(name))

export function decline(name: string): void {
  const key = suggestionKey(name)
  if (key === '') return
  try {
    window.localStorage.setItem(KEY, JSON.stringify([...read().filter((x) => x !== key), key].slice(-KEEP)))
  } catch {
    // Without storage the answer is not kept, and HQ may ask again: better than failing the tap.
  }
}
