// Tells HQ whether this device is showing a chat, and which, so a reply that lands while the owner reads
// it on one device does not buzz another (crates/hq-web/src/reply_notice.rs, docs/WEB_PUSH.md).
// A heartbeat while it is, one frame when it stops. HQ believes a device for 45 seconds, so a
// closed lid or a killed tab stops counting on its own.

import { onShownChange } from './chatsShown'

export const HEARTBEAT_MS = 20_000
const WATCH_MS = 5_000

/** One id per page load; never shown, never stored. */
const CLIENT_ID = `web-${Math.random().toString(36).slice(2, 12)}`

/** `chats` is what is on screen (lib/chatsShown.ts), or null when no chat is. */
export function presenceFrame(chats: string[] | null, client: string = CLIENT_ID) {
  return chats ? { type: 'presence', client, looking: true, chats } : { type: 'presence', client, looking: false }
}

/**
 * Sends presence for as long as it runs. `shown()` is read every few seconds, on a visibility change and
 * when a topic opens or closes; a change goes out at once, and a device that keeps looking repeats every heartbeat.
 * Returns what stops it.
 */
export function startPresence(send: (frame: object) => boolean, shown: () => string[] | null, now: () => number = Date.now): () => void {
  // What HQ was last told: the chats as one word, null for not looking, undefined before the first look.
  let last: string | null | undefined
  let sentAt = 0
  const tick = () => {
    const chats = shown()
    const key = chats && chats.join(' ')
    const t = now()
    // A device that never looked has nothing to retract.
    if (key === last && (key === null || t - sentAt < HEARTBEAT_MS)) return
    if (last === undefined && key === null) {
      last = null
      return
    }
    // A frame the socket could not take is retried at the next tick.
    if (send(presenceFrame(chats))) {
      last = key
      sentAt = t
    }
  }
  tick()
  const timer = setInterval(tick, WATCH_MS)
  document.addEventListener('visibilitychange', tick)
  const offShown = onShownChange(tick)
  return () => {
    clearInterval(timer)
    offShown()
    document.removeEventListener('visibilitychange', tick)
    if (typeof last === 'string') send(presenceFrame(null))
  }
}
