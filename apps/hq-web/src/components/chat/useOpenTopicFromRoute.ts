import { useEffect, useRef } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { topicsApi, type TopicRef } from '~/lib/topicsApi'
import type { OpenTopicOptions } from './TopicsContext'

/**
 * A link from the Vault (`/chat?topic=<id>`) opens that topic beside the main chat once Topics are on. The address is
 * cleaned afterwards so a reload does not open it again. A topic that is gone just leaves the chat as it is.
 */
export function useOpenTopicFromRoute(on: boolean, id: string | undefined, at: string | undefined, open: (topic: TopicRef, options?: OpenTopicOptions) => void) {
  const navigate = useNavigate()
  const done = useRef<string | null>(null)
  useEffect(() => {
    if (!on || !id || done.current === id) return
    done.current = id
    let live = true
    topicsApi
      .detail(id)
      .then((d) => live && open({ id: d.topic.id, tag: d.topic.tag, name: d.topic.name }, { messageId: at }))
      .catch(() => undefined)
      .finally(() => void navigate({ to: '/chat', search: {}, replace: true }))
    return () => {
      live = false
    }
  }, [on, id, at, open, navigate])
}
