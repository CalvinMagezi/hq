import { useCallback, useEffect, useRef, useState } from 'react'
import { useWS } from '~/context/WebSocketContext'
import { errorCode, topicsApi, type TopicDetail } from '~/lib/topicsApi'
import { EMPTY_FEED, isNewerRev, prependPage, refreshFeed, type Feed } from '~/lib/topicsFeed'

export type TopicLoad = { status: 'loading' } | { status: 'failed'; code: string } | { status: 'ready' }

/**
 * A topic's own messages (every stretch, folded or settled) and its page, kept current by `topics:sync`, reconnects and new
 * messages in the chat. Opened at a message (`around`), it reads that page and offers later ones instead of jumping to the end.
 */
export function useTopicView(topicId: string, around: string | undefined, latestSaved: string) {
  const { subscribe, connected } = useWS()
  const [detail, setDetail] = useState<TopicDetail | null>(null)
  const [feed, setFeed] = useState<Feed>(EMPTY_FEED)
  const [newer, setNewer] = useState<string | null>(null)
  const [load, setLoad] = useState<TopicLoad>({ status: 'loading' })
  const held = useRef(feed)
  held.current = feed
  const pinned = useRef(Boolean(around))
  const newerRef = useRef<string | null>(null)
  newerRef.current = newer

  const refresh = useCallback(async () => {
    try {
      const d = await topicsApi.detail(topicId)
      if (pinned.current) {
        // The page around a message: keep both ends, and stay on it until the reader asks for later ones.
        const page = await topicsApi.messages(topicId, { around })
        setFeed({ items: page.items, older: page.older, rev: page.rev, view: 'topics' })
        setNewer(page.newer)
        pinned.current = false
      } else if (newerRef.current === null) {
        setFeed(await refreshFeed((a) => topicsApi.messages(topicId, { before: a.before }), held.current.items.length > 0 ? held.current : null))
      }
      setDetail(d)
      setLoad({ status: 'ready' })
    } catch (err) {
      setLoad({ status: 'failed', code: errorCode(err) })
    }
  }, [topicId, around])

  useEffect(() => {
    pinned.current = Boolean(around)
    setLoad({ status: 'loading' })
    setFeed(EMPTY_FEED)
    setNewer(null)
    setDetail(null)
  }, [topicId, around])

  useEffect(() => {
    if (connected) void refresh()
  }, [connected, refresh, latestSaved])

  useEffect(
    () =>
      subscribe((msg) => {
        if (msg.type === 'topics:sync' && isNewerRev(held.current.rev, Number(msg.rev))) void refresh()
      }),
    [subscribe, refresh],
  )

  const loadOlder = useCallback(async () => {
    const f = held.current
    if (!f.older) return
    const page = await topicsApi.messages(topicId, { before: f.older })
    setFeed((prev) => prependPage(prev, page))
  }, [topicId])

  const loadNewer = useCallback(async () => {
    if (!newer) return
    const page = await topicsApi.messages(topicId, { after: newer })
    setFeed((prev) => ({ ...prev, items: [...prev.items, ...page.items.filter((i) => !prev.items.some((x) => x.itemId === i.itemId))] }))
    setNewer(page.newer)
  }, [topicId, newer])

  return { detail, feed, load, hasNewer: newer !== null, loadOlder, loadNewer, retry: refresh }
}
