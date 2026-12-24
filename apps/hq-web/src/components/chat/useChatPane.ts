import { useEffect, useState } from 'react'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore } from '~/store/threadStore'
import { useWorkPane, usePane } from '~/store/workPaneStore'
import { readAutoOpened, shouldAutoOpen, writeAutoOpened } from '~/lib/workPane'
import { readPaneMode } from '~/lib/paneMode'
import { DOCKED_QUERY } from './chatViewTypes'
import { findsChat } from '~/lib/keyWords'

/** The work pane beside the chat: its state, when it opens by itself, and the keys that reach it, find and the last reply. */
export function useChatPane(active: boolean, activeThreadId: string | null, openFind: () => void) {
  // The work pane lies over the chat below 1400 px; from 1400 it sits beside it.
  const [docked, setDocked] = useState(false)
  const pane = usePane(activeThreadId)
  const panes = useWorkPane.getState
  const waitingRequests = useHQStore((s) => s.pendingApprovalsCount)

  // Whether the pane has room beside the chat; below that it lies over it.
  useEffect(() => {
    const query = window.matchMedia(DOCKED_QUERY)
    const update = () => setDocked(query.matches)
    update()
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])

  // The pane opens by itself once per chat, when a request starts waiting for the person, and only when it has room beside the chat.
  useEffect(() => {
    if (!active || !activeThreadId) return
    const opened = readAutoOpened()
    // The Settings choice: only "automatic" opens the pane by itself.
    if (readPaneMode() !== 'auto') return
    if (!shouldAutoOpen({ waiting: waitingRequests, docked, already: opened.includes(activeThreadId) })) return
    writeAutoOpened([...opened, activeThreadId])
    panes().showTab(activeThreadId, 'needs')
  }, [active, activeThreadId, waitingRequests, docked, panes])

  // Keys for the whole chat: the pane and the last reply.
  useEffect(() => {
    if (!active) return
    const onKey = (e: KeyboardEvent) => {
      // Find searches everything said, not only the messages on screen. The desktop window has no find
      // of its own, and a browser's would only see the loaded part of one very long chat.
      if (!e.defaultPrevented && findsChat(e)) {
        e.preventDefault()
        openFind()
        return
      }
      const mod = e.ctrlKey || e.metaKey
      if (mod && !e.shiftKey && !e.altKey && e.key === '.') {
        e.preventDefault()
        if (activeThreadId) panes().toggle(activeThreadId)
        return
      }
      if (mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c') {
        const reply = [...useThreadStore.getState().threadMessages[activeThreadId ?? ''] ?? []].reverse().find((m) => m.role === 'assistant')
        // Selected text keeps the browser's own copy.
        if (reply && !window.getSelection()?.toString()) {
          e.preventDefault()
          void navigator.clipboard.writeText(reply.content)
        }
        return
      }
    }
    // The desktop app's menu sends this for Work pane, since its key never reaches the page.
    const onTogglePane = () => {
      if (activeThreadId) panes().toggle(activeThreadId)
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('hq:toggle-pane', onTogglePane)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('hq:toggle-pane', onTogglePane)
    }
  })

  return { pane, panes, waitingRequests }
}
