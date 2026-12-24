import { useHydrated } from './useHydrated'

const MAC_PLATFORM = /mac|iphone|ipad|ipod/i

/** True on Apple platforms, where Cmd is the primary modifier key. */
export function isMacPlatform(platform?: string): boolean {
  const p = platform ?? (typeof navigator !== 'undefined' ? navigator.platform : '')
  return MAC_PLATFORM.test(p)
}

/** Cmd F on a Mac, Ctrl F elsewhere. A Mac's Ctrl F moves the caret forward in a text box, so it is left alone. */
export function findsChat(e: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'altKey'>, mac: boolean = isMacPlatform()): boolean {
  if (e.shiftKey || e.altKey || e.key.toLowerCase() !== 'f') return false
  return mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey
}

/**
 * A shortcut in the words of the keyboard in front of the person. HQ's one-modifier shortcuts take Cmd as well as
 * Ctrl, so a Mac reads ⌘. The ones with a second modifier keep Ctrl, the key that reaches the page: the browser has
 * its own use for many Cmd Shift keys, and New note is Ctrl and Option together.
 */
export function keyWords(text: string, mac: boolean): string {
  if (!mac) return text
  return text.replace(/\bCtrl (Alt|Shift)?/g, (whole, second?: string) => (second === 'Alt' ? 'Ctrl Option' : second ? whole : '⌘ '))
}

/** `keyWords` for this browser. The page shell is made without a browser, so the first draw keeps Ctrl. */
export function useKeyWords(): (text: string) => string {
  const mac = useHydrated() && isMacPlatform()
  return (text) => keyWords(text, mac)
}
