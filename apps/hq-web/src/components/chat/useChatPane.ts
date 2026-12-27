import { useEffect } from 'react'
import { useThreadStore } from '~/store/threadStore'
import { useWorkPane, usePane } from '~/store/workPaneStore'
import { findsChat } from '~/lib/keyWords'

/** The work pane beside the chat: its state, and the keys that reach it, find and the last reply. */
export function useChatPane(active: boolean, activeThreadId: string | null, openFind: () => void) {
  const pane = usePane(activeThreadId)
  const panes = useWorkPane.getState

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

  return { pane, panes }
}
