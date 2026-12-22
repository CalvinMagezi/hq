import { useCallback, useMemo, useState } from 'react'
import { usePicking } from './usePicking'
import type { TopicRef, TopicsConfig } from '~/lib/topicsApi'
import type { ThreadMessage } from '~/store/threadStore'
import type { OpenTopicOptions, TopicsUi } from './TopicsContext'
import { useTopicsConfig, useTopicsFeed } from './useTopicsFeed'
import { useTopicChatList } from './useTopicChatList'

/** Topics show only in the main chat, and only when the server speaks the contract (config present) with the owner's switch on. */
export const topicsOn = (config: TopicsConfig | null, isMain: boolean): boolean => config?.enabled === true && isMain

export interface OpenedTopic extends OpenTopicOptions {
  topic: TopicRef
}

/**
 * Everything the chat needs for topics, in one place so `ChatView` stays what it is: whether topics are on (only in the
 * main chat, and only when the server speaks the contract and the owner's switch is on), the feed that replaces the flat
 * list, and which topic is open beside the chat.
 */
export function useTopicsChat(active: boolean, threadId: string | null, isMain: boolean, stored: ThreadMessage[]) {
  const { config } = useTopicsConfig(active && isMain)
  const on = topicsOn(config, isMain)
  const feed = useTopicsFeed(threadId, on, stored)
  const [opened, setOpened] = useState<OpenedTopic | null>(null)
  // The list of every topic, in the same side pane a topic opens in.
  const [browsing, setBrowsing] = useState(false)
  const openTopic = useCallback((topic: TopicRef, options: OpenTopicOptions = {}) => {
    setBrowsing(false)
    setOpened({ topic, ...options })
  }, [])
  const close = useCallback(() => {
    setBrowsing(false)
    setOpened(null)
  }, [])
  const browse = useCallback(() => setBrowsing(true), [])
  const chats = useTopicChatList(on)
  const fold = usePicking()
  const ui: TopicsUi = useMemo(() => ({ enabled: on, openTopic, fold: on ? fold : undefined }), [on, openTopic, fold])
  const list = feed.drawing ? { feed: feed.feed, tail: feed.tail, olderAvailable: feed.olderAvailable, loadOlder: feed.loadOlder } : undefined
  return { config, on, ui, list, refresh: feed.refresh, opened: on ? opened : null, open: openTopic, close, fold, chats, browsing: on && browsing, browse }
}
