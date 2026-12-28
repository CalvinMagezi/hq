// Where the card that watches HQ goes on the Screen page of a phone: in the page's own flow, so it
// does not lie over the picture it is about. The page offers the place; the card takes it.
import { useSyncExternalStore } from 'react'

let slot: HTMLElement | null = null
const listeners = new Set<() => void>()

export function setWatchSlot(element: HTMLElement | null): void {
  if (element === slot) return
  slot = element
  listeners.forEach((changed) => changed())
}

export function useWatchSlot(): HTMLElement | null {
  return useSyncExternalStore(
    (changed) => {
      listeners.add(changed)
      return () => listeners.delete(changed)
    },
    () => slot,
    () => null,
  )
}
