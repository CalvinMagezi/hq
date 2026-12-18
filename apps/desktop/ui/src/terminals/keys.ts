// The Mac editing keys a terminal is expected to take, as data: what each key sends to the shell (or
// asks the pane to do). xterm.js sends none of these for Cmd, and for Option+arrow it sends a modified
// arrow (`ESC [ 1 ; 3 D`) that zsh and many programs do not bind, where Terminal, iTerm and Ghostty
// send `ESC b` and `ESC f`. Every program the owner runs here (zsh, Claude Code) takes the readline forms.

/** What a key does in the pane: send these bytes, clear the scrollback, scroll to an end, or nothing special. */
export type KeyAction = { send: string } | { clear: true } | { scroll: 'top' | 'bottom' } | null

export interface KeyLike {
  type: string
  key: string
  metaKey: boolean
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
}

/** Which action a key press is, only for the key's down event. Option+Cmd+arrow is the app's own
 * (previous and next pane) and is never taken here. */
export function macKeyAction(e: KeyLike): KeyAction {
  if (e.type !== 'keydown' || e.ctrlKey || e.shiftKey) return null
  if (e.metaKey && !e.altKey) {
    switch (e.key) {
      case 'ArrowLeft':
        return { send: '\x01' } // start of the line
      case 'ArrowRight':
        return { send: '\x05' } // end of the line
      case 'Backspace':
        return { send: '\x15' } // delete to the start of the line
      case 'k':
        return { clear: true }
      case 'End':
        return { scroll: 'bottom' }
      case 'Home':
        return { scroll: 'top' }
    }
    return null
  }
  if (e.altKey && !e.metaKey) {
    if (e.key === 'ArrowLeft') return { send: '\x1bb' } // back one word
    if (e.key === 'ArrowRight') return { send: '\x1bf' } // forward one word
  }
  return null
}
