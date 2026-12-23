import { useSyncExternalStore, type MouseEvent } from 'react'

/** A task or a helper looked at over the page the owner is on, without leaving it. */
export interface PeekTarget {
  kind: 'task' | 'helper'
  id: string
}

let current: PeekTarget | null = null
const listeners = new Set<() => void>()

function set(next: PeekTarget | null) {
  current = next
  listeners.forEach((l) => l())
}

export const openPeek = (target: PeekTarget) => set(target)
export const closePeek = () => set(null)

export function usePeek(): PeekTarget | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => current,
    () => null,
  )
}

/** For a link to a task or a helper: a plain click peeks; a click for a new tab still follows the link. */
export function peekOnClick(target: PeekTarget) {
  return (e: MouseEvent) => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
    e.preventDefault()
    openPeek(target)
  }
}
