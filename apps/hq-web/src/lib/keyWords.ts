import { useHydrated } from './useHydrated'

const MAC_PLATFORM = /mac|iphone|ipad|ipod/i

/** True on Apple platforms, where Cmd is the primary modifier key. */
export function isMacPlatform(platform?: string): boolean {
  const p = platform ?? (typeof navigator !== 'undefined' ? navigator.platform : '')
  return MAC_PLATFORM.test(p)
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
