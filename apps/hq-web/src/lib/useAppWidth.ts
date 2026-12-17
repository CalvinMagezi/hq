import { useEffect, useState } from 'react'

/** Whether the app area (the `app` container the panes' width rules read, not the window) is at least `px` wide. */
export function useAppAtLeast(px: number): boolean {
  const [wide, setWide] = useState(false)
  useEffect(() => {
    const app = document.querySelector('.a-app')
    if (!app || typeof ResizeObserver === 'undefined') return
    const update = () => setWide(px <= app.clientWidth)
    update()
    const watch = new ResizeObserver(update)
    watch.observe(app)
    return () => watch.disconnect()
  }, [px])
  return wide
}
