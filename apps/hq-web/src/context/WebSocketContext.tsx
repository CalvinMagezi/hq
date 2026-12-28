import { createContext, useContext, useEffect, useRef, useCallback, useState, type ReactNode } from 'react'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore } from '~/store/threadStore'
import { refreshThreads } from '~/lib/threadApi'
import { handleChatEvent } from '~/lib/chatEvents'
import type { ServerFrame } from '~/gen/serverFrames.gen'
import { addSocketBytes } from '~/lib/dataUsage'
import { socketUrl } from '../lib/hqAuth'
import { onUnlockChange, unlockFrame } from '~/lib/unlockToken'
import { chatsShown } from '~/lib/chatsShown'
import { alertReplyNotice, chatOnScreen } from '~/lib/replyAlerts'
import { atHand, startPresence, watchForUse } from '~/lib/presence'
import { clearRestarting, noteRestarting, onSocketKick, returningSoon, socketDelayMs } from '~/lib/reconnect'

type MessageHandler = (msg: Record<string, unknown>) => void

/** Chat events subscribers also hear: a reply ending, and HQ's answer about a sent message (the outbox waits on these). */
export const SHARED_CHAT_EVENTS = new Set(['turn_end', 'turn_start', 'chat_duplicate', 'chat_rejected', 'steer_accepted', 'steer_applied', 'stream_update'])
/** What changed on HQ: a page that shows it refetches instead of polling (data budget, rule 5). */
export const CHANGE_EVENTS = new Set(['inbox:change', 'walk_away:change', 'skip_permissions:change', 'notes:change', 'helpers:change', 'budget:change', 'briefs:change', 'settings:change', 'task:sync', 'sessions:sync', 'note_changed', 'screen:change'])

/** Whether a frame that chat handling consumed is still one subscribers must hear. */
export function sharedWithSubscribers(type: unknown): boolean {
  return SHARED_CHAT_EVENTS.has(String(type)) || CHANGE_EVENTS.has(String(type))
}

interface WebSocketContextValue {
  /** False when the socket is not open: nothing was sent, so callers must not wait for a reply. */
  send: (data: object) => boolean
  subscribe: (handler: MessageHandler) => () => void
  connected: boolean
}

/** Sends one frame and counts it: what this browser uploads is data used too, not only what it receives. */
export function sendCounted(socket: WebSocket, data: object) {
  const text = JSON.stringify(data)
  socket.send(text)
  addSocketBytes(text.length)
}

const WebSocketContext = createContext<WebSocketContextValue | null>(null)

export function WebSocketProvider({ children }: { children: ReactNode }) {
  const { setWsConnected } = useHQStore()
  const wsRef = useRef<WebSocket | null>(null)
  const handlersRef = useRef<Set<MessageHandler>>(new Set())
  const [connected, setConnected] = useState(false)

  useEffect(() => {
    let ws: WebSocket | null = null
    let retryCount = 0
    let retryTimer: ReturnType<typeof setTimeout> | null = null
    let disposed = false
    let fetchingTicket = false

    const scheduleRetry = () => {
      const delay = socketDelayMs(retryCount, returningSoon())
      retryCount++
      retryTimer = setTimeout(() => void connect(), delay)
    }

    const connect = async () => {
      const wsProtocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
      let wsUrl: string
      fetchingTicket = true
      try {
        wsUrl = await socketUrl(`${wsProtocol}//${window.location.host}/ws`)
      } catch {
        if (!disposed) scheduleRetry()
        return
      } finally {
        fetchingTicket = false
      }
      if (disposed) return

      ws = new WebSocket(wsUrl)
      wsRef.current = ws

      const connectTimeout = setTimeout(() => {
        if (ws && ws.readyState === WebSocket.CONNECTING) ws.close()
      }, 10_000)

      ws.onopen = () => {
        clearTimeout(connectTimeout)
        retryCount = 0
        clearRestarting()
        setWsConnected(true)
        setConnected(true)
        // A Private chat's frames reach this socket only once it carries the app's unlock.
        ws?.send(JSON.stringify(unlockFrame()))
        // Replies may have finished while the socket was down; their turn_end is gone.
        const socket = ws
        void refreshThreads()
          .catch(() => {})
          .then(() => {
            // A reply running while the page was away: ask what it wrote so far.
            for (const id of Object.keys(useThreadStore.getState().live)) {
              if (socket?.readyState === WebSocket.OPEN) sendCounted(socket, { type: 'resume', thread_id: id })
            }
          })
      }
      ws.onerror = () => { clearTimeout(connectTimeout) }
      ws.onclose = () => {
        clearTimeout(connectTimeout)
        setWsConnected(false)
        setConnected(false)
        wsRef.current = null
        if (!disposed) scheduleRetry()
      }
      ws.onmessage = (e) => {
        try {
          if (typeof e.data === 'string') addSocketBytes(e.data.length)
          const msg = JSON.parse(e.data) as Record<string, unknown>
          if (handleChatEvent(msg)) {
            if (sharedWithSubscribers(msg.type)) for (const handler of handlersRef.current) handler(msg)
            return
          }
          if (msg.type === 'notification:badge_count') {
            const unread = (msg.unread_count as number | undefined) ?? 0
            const pending = (msg.pending_approvals_count as number | undefined) ?? 0
            const updates = msg.unread_updates_count as number | undefined
            useHQStore.getState().setNotificationCounts(unread, pending, updates, msg.away_count as number | undefined)
          }

          if (msg.type === 'notification:resolved') {
            const id = msg.id as string | undefined
            const newState = (msg.new_state as import('~/lib/notificationsApi').NotificationState | undefined) ?? 'approved'
            if (id) {
              useHQStore.getState().updateNotificationState(id, newState)
            }
          }

          if (msg.type === 'task:created' || msg.type === 'task:updated') {
            const task = msg.task as import('~/lib/tasksApi').TaskItem | undefined
            if (task) useHQStore.getState().upsertTask(task)
          }

          if (msg.type === 'task:deleted') {
            const id = msg.id as string | undefined
            if (id) useHQStore.getState().removeTask(id)
          }

          // HQ decided this reply is worth an alert (it heard that no device shows the chat).
          const frame = msg as unknown as ServerFrame
          if (frame.type === 'reply_notice' && !(atHand() && chatOnScreen(useHQStore.getState().globalChatOpen))) {
            void alertReplyNotice(Number(frame.count) || 1, frame.needs === true, frame.topic)
          }

          if (msg.type === 'system:restarting') noteRestarting(msg.expected_secs)

          if (msg.type === 'system:notice') {
            const message = msg.message as string | undefined
            if (message) useHQStore.getState().setSystemNotice(message)
          }

          for (const handler of handlersRef.current) {
            handler(msg)
          }
        } catch (err) {
          // One bad frame must not end the stream, but it must not vanish either.
          console.error('WebSocketProvider: could not handle a message', err)
        }
      }
    }

    // Coming back online or to the foreground: retry now instead of waiting out the backoff.
    const reconnectNow = () => {
      if (document.visibilityState !== 'visible') return
      // A socket that survived the background missed nothing it can prove; reload the list anyway.
      if (ws && ws.readyState === WebSocket.OPEN) {
        void refreshThreads().catch(() => {})
        return
      }
      connectNow()
    }
    // Skips whatever is left of the backoff, unless a socket is open or on its way.
    const connectNow = () => {
      if (disposed || fetchingTicket || (ws && (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN))) return
      if (retryTimer) clearTimeout(retryTimer)
      retryCount = 0
      void connect()
    }
    // `/api/hello` answered again after not answering: HQ is back.
    const offKick = onSocketKick(connectNow)
    window.addEventListener('online', reconnectNow)
    document.addEventListener('visibilitychange', reconnectNow)
    // Unlocking or locking the app tells the open socket at once.
    const offUnlock = onUnlockChange(() => {
      if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(unlockFrame()))
    })

    // The owner watches a chat here when the page is in front, in use, and on the chat (or its overlay) or a topic.
    const stopWatching = watchForUse()
    const stopPresence = startPresence(
      (frame) => {
        if (ws?.readyState !== WebSocket.OPEN) return false
        sendCounted(ws, frame)
        return true
      },
      () => (atHand() ? chatsShown(useHQStore.getState().globalChatOpen) : null),
    )

    void connect()
    return () => {
      disposed = true
      stopPresence()
      stopWatching()
      offUnlock()
      offKick()
      window.removeEventListener('online', reconnectNow)
      document.removeEventListener('visibilitychange', reconnectNow)
      if (retryTimer) clearTimeout(retryTimer)
      ws?.close()
    }
  }, [setWsConnected])

  const send = useCallback((data: object) => {
    if (wsRef.current?.readyState !== WebSocket.OPEN) return false
    sendCounted(wsRef.current, data)
    return true
  }, [])

  const subscribe = useCallback((handler: MessageHandler) => {
    handlersRef.current.add(handler)
    return () => { handlersRef.current.delete(handler) }
  }, [])

  return (
    <WebSocketContext.Provider value={{ send, subscribe, connected }}>
      {children}
    </WebSocketContext.Provider>
  )
}

/** The socket when there is a provider, else null: for hooks that also run in tests and the prerender. */
export function useWSOptional() {
  return useContext(WebSocketContext)
}

export function useWS() {
  const ctx = useContext(WebSocketContext)
  if (!ctx) throw new Error('useWS must be used within WebSocketProvider')
  return ctx
}
