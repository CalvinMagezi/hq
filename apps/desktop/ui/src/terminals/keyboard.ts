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

/** Whether an element is a terminal's own keyboard input (xterm.js's hidden textarea), the one thing that must not keep
 * the keyboard while the terminal is covered. */
export function isTerminalInput(el: { classList?: { contains(name: string): boolean } } | null | undefined): boolean {
  return !!el?.classList?.contains('xterm-helper-textarea')
}

/** What Cmd W does: put away a helper's view or a panel that covers the terminals, ask before ending a pane that
 * has an agent in it, else close the pane. */
export function closeKeyDoes(s: { helperOpen: boolean; panelOpen: boolean; hasAgent: boolean }): 'helper' | 'panel' | 'ask' | 'close' {
  if (s.helperOpen) return 'helper'
  if (s.panelOpen) return 'panel'
  return s.hasAgent ? 'ask' : 'close'
}

/** Keys that are only a modifier (or a key with no character yet). Pressing one is how a shortcut starts, not a reply. */
const BARE_MODIFIERS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock', 'Fn', 'FnLock', 'NumLock', 'ScrollLock', 'Hyper', 'Super', 'Dead', 'Process', 'Unidentified'])

/** Whether a key press closes a pane whose program already ended ("Press any key to close"). A modifier on its own does
 * not, nor does anything held with Cmd: those are the person starting Cmd C to copy the message, or Cmd Tab to leave. */
export function closesEndedPane(e: { key: string; metaKey: boolean }): boolean {
  return !e.metaKey && !BARE_MODIFIERS.has(e.key)
}

/** Whether an element is a field the person types words into (a name, the folder, the find bar), as opposed to the
 * terminal's own hidden input. The page's capture-phase keys must leave what is typed there alone. */
export function isTextField(el: { tagName?: string; classList?: { contains(name: string): boolean } } | null | undefined): boolean {
  const tag = el?.tagName?.toUpperCase()
  if (tag === 'INPUT' || tag === 'SELECT') return true
  return tag === 'TEXTAREA' && !isTerminalInput(el)
}

/** Whether the terminal may take the keyboard from `active`, the element that has it now. A field being typed in always
 * keeps it. Anything else (a row of the sidebar reached with Tab) keeps it too when only a timed look asks: what the
 * person just did (`asked`) may move the keyboard, a poll may only pick it up where nothing has it. */
export function mayTakeKeyboard(active: Parameters<typeof isTextField>[0], asked: boolean): boolean {
  if (isTextField(active)) return false
  const tag = active?.tagName?.toUpperCase()
  return asked || tag === undefined || tag === 'BODY' || isTerminalInput(active)
}
