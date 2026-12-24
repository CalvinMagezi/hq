/** The step an arrow key takes in a row of tabs (sideways only) or a set of choices (any way). */
export function groupStep(role: string | null, key: string): 1 | -1 | 0 {
  if (role !== 'tab' && role !== 'radio') return 0
  if (key === 'ArrowRight' || (role === 'radio' && key === 'ArrowDown')) return 1
  if (key === 'ArrowLeft' || (role === 'radio' && key === 'ArrowUp')) return -1
  return 0
}

/**
 * Arrow keys pick the next tab or choice in any `tablist` or `radiogroup` on the page, as a screen
 * reader says they do. A group that answers the keys itself has already prevented the default.
 */
export function startGroupKeys(): () => void {
  const onKey = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || !(e.target instanceof Element)) return
    const role = e.target.getAttribute('role')
    const step = groupStep(role, e.key)
    const group = step && e.target.closest('[role="tablist"],[role="radiogroup"]')
    if (!group) return
    const items = [...group.querySelectorAll<HTMLElement>(`[role="${role}"]:not(:disabled)`)]
    const next = items[(items.indexOf(e.target as HTMLElement) + step + items.length) % items.length]
    if (!next || next === e.target) return
    e.preventDefault()
    next.focus()
    next.click()
  }
  document.addEventListener('keydown', onKey)
  return () => document.removeEventListener('keydown', onKey)
}
