import { useEffect, useRef } from 'react'
import { useWSOptional } from '~/context/WebSocketContext'

/** Calls `refresh` when the server pushes one of `types`, so a polled panel updates at once and its timer is only a fallback. */
export function useRefreshOn(types: readonly string[], refresh: () => void | Promise<void>): void {
  const subscribe = useWSOptional()?.subscribe
  const key = types.join('|')
  // Read at call time, so a caller's inline function does not subscribe again on every draw.
  const latest = useRef(refresh)
  latest.current = refresh
  useEffect(() => {
    if (!subscribe) return
    const wanted = key.split('|')
    return subscribe((msg) => {
      if (wanted.includes(msg.type as string)) void latest.current()
    })
  }, [subscribe, key])
}

/**
 * Calls `refresh` when the socket comes back, since events sent while it was down are gone. What opens on a
 * live socket has just loaded, so it is not told to load again.
 */
export function useCatchUp(refresh: () => void | Promise<void>): void {
  const connected = useWSOptional()?.connected ?? false
  const was = useRef(connected)
  const latest = useRef(refresh)
  latest.current = refresh
  useEffect(() => {
    if (connected && !was.current) void latest.current()
    was.current = connected
  }, [connected])
}
