// Tells HQ whether this device is showing the chat, so a reply that lands while the owner reads
// it on one device does not buzz another (crates/hq-web/src/reply_notice.rs, docs/WEB_PUSH.md).
// A heartbeat while it is, one frame when it stops. HQ believes a device for 45 seconds, so a
// closed lid or a killed tab stops counting on its own.

export const HEARTBEAT_MS = 20_000
const WATCH_MS = 5_000

/** One id per page load; never shown, never stored. */
const CLIENT_ID = `web-${Math.random().toString(36).slice(2, 12)}`

export function presenceFrame(looking: boolean, client: string = CLIENT_ID) {
  return { type: 'presence', client, looking }
}

/**
 * Sends presence for as long as it runs. `looking()` is read every few seconds and on a visibility
 * change; a change goes out at once, and a device that keeps looking repeats every heartbeat.
 * Returns what stops it.
 */
export function startPresence(send: (frame: object) => boolean, looking: () => boolean, now: () => number = Date.now): () => void {
  let last: boolean | null = null
  let sentAt = 0
  const tick = () => {
    const now_ = looking()
    const t = now()
    // A device that never looked has nothing to retract.
    if (now_ === last && (!now_ || t - sentAt < HEARTBEAT_MS)) return
    if (last === null && !now_) {
      last = false
      return
    }
    // A frame the socket could not take is retried at the next tick.
    if (send(presenceFrame(now_))) {
      last = now_
      sentAt = t
    }
  }
  tick()
  const timer = setInterval(tick, WATCH_MS)
  document.addEventListener('visibilitychange', tick)
  return () => {
    clearInterval(timer)
    document.removeEventListener('visibilitychange', tick)
    if (last) send(presenceFrame(false))
  }
}
