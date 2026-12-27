import { useEffect, useRef } from 'react'
import { useHQStore } from '~/store/hqStore'
import { markNotificationRead } from '~/lib/notificationsApi'

/**
 * Marks what was shown under While you were away as seen when the owner leaves that screen or closes the page. Coming
 * back from another tab of the browser does not count: the lines are still on screen.
 */
export function useSeenOnLeave(showing: boolean, ids: string[]): void {
  const latest = useRef<string[]>([])
  useEffect(() => {
    if (showing) latest.current = ids
  })
  useEffect(() => {
    if (!showing) return
    const seen = () => {
      const left = latest.current
      latest.current = []
      for (const id of left) {
        useHQStore.getState().markNotificationRead(id)
        markNotificationRead(id).catch(() => undefined)
      }
    }
    window.addEventListener('pagehide', seen)
    return () => {
      window.removeEventListener('pagehide', seen)
      seen()
    }
  }, [showing])
}
