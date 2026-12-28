import { useEffect } from 'react'
import { useEdition } from '~/lib/edition'
import { topicUnread } from '~/lib/topicSections'
import { useHQStore } from '~/store/hqStore'
import { useTopicsConfig } from '../chat/useTopicsFeed'
import { useTopicList } from './useTopicList'

/** Tells the Work page how many topics have a new answer. Asks nothing where topics are off, and in Lite, which has none. */
export function useTopicsNow(): void {
  const edition = useEdition()
  const { on } = useTopicsConfig(edition === 'full' || edition === 'mobile')
  const { topics } = useTopicList(on)
  const setUnread = useHQStore((s) => s.setTopicsUnread)
  const list = on ? (topics ?? []) : []
  const unread = list.filter(topicUnread).length
  // Braces, not a bare arrow: the saved store's setter returns a value, and React would call it as the cleanup.
  useEffect(() => {
    setUnread(unread)
  }, [unread, setUnread])
}
