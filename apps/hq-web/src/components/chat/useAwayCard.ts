import { useEffect, useState } from 'react'
import { useHQStore } from '~/store/hqStore'
import { awayView, readLeftAt, writeLeftAt } from '~/lib/awayCard'

/** "While you were away": read once as the chat opens, then kept current as the person leaves again. */
export function useAwayCard() {
  const [away, setAway] = useState(() => ({ leftAt: readLeftAt(), now: Date.now(), cleared: false }))
  const updates = useHQStore((s) => s.notifications)
  useEffect(() => {
    const mark = () => writeLeftAt(Date.now())
    const onHide = () => {
      if (document.visibilityState === 'hidden') mark()
    }
    document.addEventListener('visibilitychange', onHide)
    window.addEventListener('pagehide', mark)
    return () => {
      document.removeEventListener('visibilitychange', onHide)
      window.removeEventListener('pagehide', mark)
      mark()
    }
  }, [])
  const card = away.cleared ? null : awayView(updates, away.leftAt, away.now)
  /** The person dismissed the card: it stays gone until they leave again. */
  const clear = () => {
    writeLeftAt(Date.now())
    setAway((a) => ({ ...a, cleared: true }))
  }
  return { card, clear }
}
