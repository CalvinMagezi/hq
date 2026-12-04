import { createContext, useContext } from 'react'
import type { TopicRef } from '~/lib/topicsApi'
import type { Picking } from './usePicking'

/** How a row anywhere in the chat opens a topic. `focus` puts the cursor in the topic's own box ("Continue there"). */
export interface OpenTopicOptions {
  /** Open at this message (a "From" chip, a notification, a search hit). */
  messageId?: string
  focus?: boolean
}

export interface TopicsUi {
  /** Topics are on and the server speaks the contract. Everything topic-shaped is hidden when this is false. */
  enabled: boolean
  openTopic: (topic: TopicRef, options?: OpenTopicOptions) => void
  /** Picking messages in the chat to fold them. Absent when topics are off. */
  fold?: Picking
}

const OFF: TopicsUi = { enabled: false, openTopic: () => undefined }

export const TopicsUiContext = createContext<TopicsUi>(OFF)

/** The topic switch and the way to open a topic; with no provider (a test, an earlier chat) topics are off. */
export const useTopicsUi = (): TopicsUi => useContext(TopicsUiContext)
