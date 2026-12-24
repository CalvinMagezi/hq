import { useEffect } from 'react'
import { useEdition } from '~/lib/edition'
import { topicRunning } from '~/lib/topicSections'
import { useHQStore } from '~/store/hqStore'
import { useTopicsConfig } from '../chat/useTopicsFeed'
import { useTopicList } from './useTopicList'

/** Tells the rail and the bar whether HQ is at work in a topic. Asks nothing where topics are off, and in Lite, which has none. */
export function useTopicsWorking(): void {
  const edition = useEdition()
  const { on } = useTopicsConfig(edition === 'full' || edition === 'mobile')
  const { topics, chats } = useTopicList(on)
  const setWorking = useHQStore((s) => s.setTopicsWorking)
  const working = on && ((topics ?? []).some(topicRunning) || chats.some(topicRunning))
  // Braces, not a bare arrow: the saved store's setter returns a value, and React would call it as the cleanup.
  useEffect(() => {
    setWorking(working)
  }, [working, setWorking])
}
