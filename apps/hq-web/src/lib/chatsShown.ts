// Which chats this page has on screen, for HQ (lib/presence.ts): what is in front of the owner has been seen, so it neither
// alerts another device nor counts as a new answer. The address says it for the main chat; an open topic says its own.

/** How the frame names the main chat, whose id the page may not know yet. */
export const MAIN_CHAT = 'main'

const topics = new Map<symbol, string | undefined>()
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((fn) => fn())

/** A topic is on screen, with its chat's thread once it has one. Returns what takes it off again. */
export function showTopicChat(threadId: string | undefined): () => void {
  const key = Symbol('topic')
  topics.set(key, threadId)
  changed()
  return () => {
    topics.delete(key)
    changed()
  }
}

/** Hears every change of what is on screen, so HQ is told at once and not at the next heartbeat. */
export function onShownChange(fn: () => void): () => void {
  listeners.add(fn)
  return () => void listeners.delete(fn)
}

/** The chats a person has in front of them now, or null when no chat is on screen. A topic with no chat of its own yet is on screen with none. */
export function chatsShown(overlayOpen: boolean): string[] | null {
  if (typeof document === 'undefined' || document.visibilityState !== 'visible') return null
  const main = overlayOpen || window.location.pathname.startsWith('/chat')
  if (!main && topics.size === 0) return null
  return [...(main ? [MAIN_CHAT] : []), ...[...topics.values()].flatMap((id) => id ?? [])]
}
