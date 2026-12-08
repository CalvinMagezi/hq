// Keyboard use of the sidebar. The rows are `div role=button` with a click handler, so a browser
// gives them focus (tabindex) but does nothing on Enter or Space. One delegated handler makes them
// act like the buttons they say they are, without a handler per row.

/** The part of an element the handler reads, so a test needs no document. */
export interface Pressable {
  tagName: string
  getAttribute(name: string): string | null
}

export interface KeyLike {
  key: string
  ctrlKey: boolean
  metaKey: boolean
  altKey: boolean
  shiftKey: boolean
  defaultPrevented: boolean
  repeat: boolean
}

/** Whether this key press should click the element it landed on. Only a `role=button` that is not
 * a real button or field (those already do it themselves), on a bare Enter or Space. */
export function shouldClick(e: KeyLike, target: Pressable | null): boolean {
  if (!target || e.defaultPrevented || e.repeat) return false
  if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false
  if (e.key !== 'Enter' && e.key !== ' ') return false
  if (target.getAttribute('role') !== 'button') return false
  const tag = target.tagName.toUpperCase()
  return tag !== 'BUTTON' && tag !== 'INPUT' && tag !== 'TEXTAREA' && tag !== 'A'
}

/** Listens on the document. Returns the way to stop. */
export function installRowKeys(doc: Document): () => void {
  const onKey = (e: KeyboardEvent) => {
    const target = e.target instanceof Element ? e.target : null
    if (!shouldClick(e, target)) return
    // Space would scroll the sidebar, and Enter would fall through to whatever is behind.
    e.preventDefault()
    target?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
  }
  doc.addEventListener('keydown', onKey)
  return () => doc.removeEventListener('keydown', onKey)
}
