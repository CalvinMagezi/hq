// Tells HQ whether the owner is watching a chat on this device, and which, so a reply that lands while they
// read it here does not buzz another device (crates/hq-web/src/reply_notice.rs, docs/WEB_PUSH.md).
// A heartbeat while it is, one frame when it stops. HQ believes a device for 45 seconds, so a
// closed lid or a killed tab stops counting on its own.

import { onShownChange } from './chatsShown'

export const HEARTBEAT_MS = 20_000
const WATCH_MS = 5_000

/** A page not touched for this long is not being watched, however visible: a desktop left open on the chat
 * must not keep a reply from reaching the owner's phone. */
export const IDLE_MS = 3 * 60_000
const USE_EVENTS = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart', 'focus'] as const
let usedAt = Date.now()

/** Notes each time the person uses the page. Returns what stops it. */
export function watchForUse(now: () => number = Date.now): () => void {
  const used = () => {
    usedAt = now()
  }
  const shown = () => {
    if (document.visibilityState === 'visible') used()
  }
  used()
  for (const e of USE_EVENTS) window.addEventListener(e, used, { capture: true, passive: true })
  document.addEventListener('visibilitychange', shown)
  return () => {
    for (const e of USE_EVENTS) window.removeEventListener(e, used, { capture: true })
    document.removeEventListener('visibilitychange', shown)
  }
}

/** Whether the page has the person's attention: its window has focus and they used it lately. */
export function atHand(now: number = Date.now()): boolean {
  return document.hasFocus() && now - usedAt < IDLE_MS
}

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
