import { useCallback, useEffect, useMemo, useState } from 'react'
import { toggled } from '~/lib/topicPick'

/** Picking messages one by one: the chat (to fold them) and a topic (to move them out) each have their own. */
export interface Picking {
  active: boolean
  ids: ReadonlySet<string>
  /** Starts picking, with this message already picked when there is one. */
  start: (id?: string) => void
  toggle: (id: string) => void
  cancel: () => void
}

export function usePicking(): Picking {
  const [state, setState] = useState<{ active: boolean; ids: ReadonlySet<string> }>({ active: false, ids: new Set() })
  const start = useCallback((id?: string) => setState({ active: true, ids: new Set(id ? [id] : []) }), [])
  const toggle = useCallback((id: string) => setState((s) => ({ ...s, ids: toggled(s.ids, id) })), [])
  const cancel = useCallback(() => setState({ active: false, ids: new Set() }), [])
  // Esc leaves picking, as it closes a sheet.
  useEffect(() => {
    if (!state.active) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') cancel()
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [state.active, cancel])
  return useMemo(() => ({ ...state, start, toggle, cancel }), [state, start, toggle, cancel])
}

/** The state of a chat with no topics: nothing is being picked and nothing can start. */
export const NOT_PICKING: Picking = { active: false, ids: new Set(), start: () => undefined, toggle: () => undefined, cancel: () => undefined }
