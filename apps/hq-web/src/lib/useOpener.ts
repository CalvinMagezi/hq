import { useState } from 'react'

/**
 * What had the focus when this was first drawn, which is the button that opened it. Asking later, in an
 * effect, finds a field with `autoFocus` inside the dialog instead, and the focus is lost when it closes.
 */
export function useOpener(): HTMLElement | null {
  return useState(() => (typeof document === 'undefined' ? null : (document.activeElement as HTMLElement | null)))[0]
}
