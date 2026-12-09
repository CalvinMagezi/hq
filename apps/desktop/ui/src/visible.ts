// A window nobody can see has nothing to redraw. Timers that only refresh what is on screen run
// through this, so a hidden or minimised window (the web view keeps its timers going) makes no
// calls to the app. The page looks again at once when it becomes visible (see `onShown`).

/** What `visibleOnly` needs from a document. */
export interface Seen {
  hidden: boolean
}

/** `fn`, skipped while the document is hidden. */
export function visibleOnly(doc: Seen, fn: () => void): () => void {
  return () => {
    if (!doc.hidden) fn()
  }
}

/** Runs `fn` each time the document comes back into view. Returns what takes the listener off. */
export function onShown(doc: Document, fn: () => void): () => void {
  const on = () => {
    if (!doc.hidden) fn()
  }
  doc.addEventListener('visibilitychange', on)
  return () => doc.removeEventListener('visibilitychange', on)
}
