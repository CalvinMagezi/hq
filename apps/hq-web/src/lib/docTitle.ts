import { useEffect, useSyncExternalStore } from 'react'

// The browser tab says which place is open ("Vault · HQ"). A note, a task or a helper that is open
// adds its own name in front, so two tabs (and the history list) can be told apart.

const MAX_NAME = 60

let detail: string | null = null
const listeners = new Set<() => void>()

/** A name safe for a title: one line, no stray spaces, cut when long. */
export function cleanDetail(name: string | null | undefined): string | null {
  const one = (name ?? '').replace(/\s+/g, ' ').trim()
  if (!one) return null
  return one.length > MAX_NAME ? `${one.slice(0, MAX_NAME - 1).trimEnd()}…` : one
}

/** The title for a place with an open item. The desktop app reads the plain place from its window's
 *  title to move its sidebar, so there (`inShell`) the title stays as it was. */
export function titleWithDetail(base: string, name: string | null, inShell: boolean): string {
  if (!name || inShell) return base
  return `${name} · ${base}`
}

export function inDesktopShell(): boolean {
  return typeof document !== 'undefined' && document.documentElement.dataset.hqShell === 'desktop'
}

function setDetail(next: string | null) {
  if (detail === next) return
  detail = next
  for (const l of listeners) l()
}

/** The open item's name, or null. Read by the root, which writes the title. */
export function useDetailTitle(): string | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => detail,
    () => null,
  )
}

/** Name the open item for the tab title while this component is mounted. */
export function useNameTheTab(name: string | null | undefined): void {
  const clean = cleanDetail(name)
  useEffect(() => {
    setDetail(clean)
    return () => setDetail(null)
  }, [clean])
}
