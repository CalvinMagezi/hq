import { useEffect, useState } from 'react'
import { useHQStore } from '~/store/hqStore'

/** A first connection that takes longer than this is worth a word. */
export const OPENING_QUIET_MS = 6_000

/**
 * True while the page makes its first connection and nothing suggests trouble yet. "Reconnecting" and "Send turns on
 * when HQ is back" are about a link that was lost; on a page that is only just opening they read as a fault.
 */
export function useOpening(): boolean {
  const connectedOnce = useHQStore((s) => s.connectedOnce)
  const [quiet, setQuiet] = useState(true)
  useEffect(() => {
    if (connectedOnce) return
    const id = window.setTimeout(() => setQuiet(false), OPENING_QUIET_MS)
    return () => window.clearTimeout(id)
  }, [connectedOnce])
  return !connectedOnce && quiet
}
