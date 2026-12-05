import { useCallback, useEffect, useState } from 'react'
import { errorCode, topicsApi, type TopicDetail } from '~/lib/topicsApi'

export type TopicPageLoad = { status: 'loading' } | { status: 'failed'; code: string } | { status: 'ready'; detail: TopicDetail }

/** One topic as the Vault shows it: read again after every change to its notes or folders. */
export function useTopicPage(id: string): { load: TopicPageLoad; refresh: () => Promise<void> } {
  const [load, setLoad] = useState<TopicPageLoad>({ status: 'loading' })
  const refresh = useCallback(async () => {
    try {
      setLoad({ status: 'ready', detail: await topicsApi.detail(id) })
    } catch (err) {
      setLoad((prev) => (prev.status === 'ready' ? prev : { status: 'failed', code: errorCode(err) }))
    }
  }, [id])
  useEffect(() => {
    setLoad({ status: 'loading' })
    void refresh()
  }, [refresh])
  return { load, refresh }
}
