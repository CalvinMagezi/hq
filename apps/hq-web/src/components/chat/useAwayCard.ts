import { useEffect, useState } from 'react'
import { useHQStore } from '~/store/hqStore'
import { awayCardView, awayFolds, awayView, readLeftAt, writeLeftAt } from '~/lib/awayCard'
import type { TopicItem } from '~/lib/topicsApi'

/** "While you were away": read once as the chat opens, then kept current as the person leaves again. */
export function useAwayCard(topicItems: TopicItem[] = []) {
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
  // The folds of this return (cards folded since the person left) share the card with what happened: one place to land.
  const [undone, setUndone] = useState(false)
  const folds = undone ? null : awayFolds(topicItems, away.leftAt, away.now)
  const card = away.cleared ? null : awayCardView(awayView(updates, away.leftAt, away.now), folds, away.leftAt)
  /** The person dismissed the card: it stays gone until they leave again. */
  const clear = () => {
    writeLeftAt(Date.now())
    setAway((a) => ({ ...a, cleared: true }))
  }
  return { card, clear, foldsUndone: () => setUndone(true) }
}
