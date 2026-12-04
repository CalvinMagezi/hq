import { useCallback, useRef, useState } from 'react'
import { topicsApi } from '~/lib/topicsApi'
import type { EditImpact } from '~/lib/topicEdit'

export interface PendingDrop {
  impact: EditImpact
  /** The person said go ahead: send again, this time with `confirm_drop`. */
  go: () => void
}

/**
 * Asks the server ahead of time what an edit or regenerate would delete, so the warning comes before anything leaves the
 * box. Only with topics on. If the question fails the send goes ahead and the server's own guard still refuses it.
 */
export function useEditGuard(topicsOn: boolean, threadId: string | null) {
  const [drop, setDrop] = useState<PendingDrop | null>(null)
  const confirmed = useRef(false)

  /** Messages in topics that the edit from `fromMessageId` would take with it, or null when none or topics are off. */
  const check = useCallback(
    async (fromMessageId: string): Promise<EditImpact | null> => {
      if (!topicsOn || !threadId || confirmed.current) return null
      try {
        const impact = await topicsApi.editImpact(threadId, fromMessageId)
        return impact.messages > 0 ? impact : null
      } catch {
        return null
      }
    },
    [topicsOn, threadId],
  )

  const ask = useCallback((impact: EditImpact, again: () => void) => {
    setDrop({
      impact,
      go: () => {
        confirmed.current = true
        setDrop(null)
        again()
      },
    })
  }, [])

  /** Whether this send is the confirmed one; reads once, so the next edit asks again. */
  const take = useCallback((): boolean => {
    const was = confirmed.current
    confirmed.current = false
    return was
  }, [])

  const cancel = useCallback(() => setDrop(null), [])
  return { drop, check, ask, take, cancel }
}
