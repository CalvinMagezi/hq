// Whether the screen is shown to fingers: a phone or a tablet, or a window as narrow as one.
import { useSyncExternalStore } from 'react'

const QUERY = '(max-width: 767px), (pointer: coarse)'

function subscribe(changed: () => void): () => void {
  const media = window.matchMedia?.(QUERY)
  media?.addEventListener('change', changed)
  return () => media?.removeEventListener('change', changed)
}

export function useTouchLayout(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => window.matchMedia?.(QUERY).matches ?? false,
    () => false,
  )
}
