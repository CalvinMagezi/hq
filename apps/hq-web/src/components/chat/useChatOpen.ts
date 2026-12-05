import { useEffect } from 'react'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore } from '~/store/threadStore'
import { refreshThreads, loadMessages } from '~/lib/threadApi'
import { COMPOSE_PARAM, THREAD_PARAM } from './chatViewTypes'

/**
 * Opens the chat an address or an alert names (or the main chat), loads its messages, and stops
 * counting replies as unread once the chat is on screen. Only the visible instance does any of it.
 */
export function useChatOpen(active: boolean, threadId: string | undefined, activeThreadId: string | null, focusInput: () => void) {
  const setActiveThread = useThreadStore((s) => s.setActiveThread)
  const clearChatUnread = useHQStore((s) => s.clearChatUnread)

  useEffect(() => {
    if (!active) return
    const linked = threadId ?? new URLSearchParams(window.location.search).get(THREAD_PARAM)
    // "Ask HQ" links here with compose=1: their words wait in the main chat's box, there is no start screen to open.
    // The router writes its search values as JSON, so the 1 may come quoted.
    const compose = !linked && new URLSearchParams(window.location.search).get(COMPOSE_PARAM)?.replace(/"/g, '') === '1'
    if (compose) {
      const url = new URL(window.location.href)
      url.searchParams.delete(COMPOSE_PARAM)
      window.history.replaceState(null, '', url.toString())
    }
    if (linked) setActiveThread(linked)
    if (linked && !threadId) {
      const url = new URL(window.location.href)
      url.searchParams.delete(THREAD_PARAM)
      window.history.replaceState(null, '', url.toString())
    }
    refreshThreads()
      .then((list) => {
        const current = useThreadStore.getState().activeThreadId
        const main = list.find((t) => t.main)?.threadId ?? null
        // A remembered chat that is gone opens the main chat (or, on an older HQ, the start screen).
        if (current && !list.some((t) => t.threadId === current)) setActiveThread(main)
        // Opening Chat with nothing chosen, or from "Ask HQ", lands in the main chat: that is where the words wait.
        else if (!linked && main && (!current || compose)) setActiveThread(main)
      })
      .catch((err) => console.warn('ChatView: failed to list threads', err))
    focusInput()
  }, [active, setActiveThread, threadId])

  useEffect(() => {
    if (!active || !activeThreadId) return
    void loadMessages(activeThreadId).catch((err) => console.warn('ChatView: failed to load messages', err))
  }, [active, activeThreadId])

  // Replies that arrived while nobody was looking stop counting once the chat is on screen.
  useEffect(() => {
    if (!active) return
    const clearIfSeen = () => {
      if (document.visibilityState === 'visible') clearChatUnread()
    }
    clearIfSeen()
    document.addEventListener('visibilitychange', clearIfSeen)
    return () => document.removeEventListener('visibilitychange', clearIfSeen)
  }, [active, clearChatUnread])
}
