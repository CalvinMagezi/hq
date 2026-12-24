import { useEffect } from 'react'
import { useEdition } from '~/lib/edition'
import { topicRunning, topicUnread } from '~/lib/topicSections'
import { useHQStore } from '~/store/hqStore'
import { useTopicsConfig } from '../chat/useTopicsFeed'
import { useTopicList } from './useTopicList'

/** Tells the rail and the bar whether HQ is at work in a topic, and how many have a new answer. Asks nothing where topics are off, and in Lite, which has none. */
export function useTopicsNow(): void {
  const edition = useEdition()
  const { on } = useTopicsConfig(edition === 'full' || edition === 'mobile')
  const { topics } = useTopicList(on)
  const setNow = useHQStore((s) => s.setTopicsNow)
  const list = on ? (topics ?? []) : []
  const working = list.some(topicRunning)
  const unread = list.filter(topicUnread).length
  // Braces, not a bare arrow: the saved store's setter returns a value, and React would call it as the cleanup.
  useEffect(() => {
    setNow(working, unread)
  }, [working, unread, setNow])
}
