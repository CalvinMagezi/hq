// Dragging a space in the sidebar, or a tab in the strip, to a new place. Pointer events, not the
// browser's own drag and drop: the window's file drop (Finder to sidebar) would swallow those.

/** Where a dragged item goes, as the index `move_space` and `move_tab` take: the position in the list
 * once the dragged one is out of it. `mids` is the middle of every *other* item along the drag's axis,
 * in order; `at` is the pointer on the same axis. */
export function dropIndex(mids: number[], at: number): number {
  let n = 0
  for (const mid of mids) {
    if (at > mid) n += 1
    else break
  }
  return n
}

/** How far the pointer must go before a press becomes a drag, so a plain click stays a click. */
export const DRAG_FROM = 5

export interface Reorder {
  /** True from the first move of a drag until the pointer lets go; the page does not redraw meanwhile. */
  active(): boolean
}

/** Makes the children of `list` matching `item` draggable along `axis`. `to` is told the new index. A
 * press on a button, a field or `.rename` does not start one. */
export function reorderable(
  list: HTMLElement,
  item: string,
  axis: 'x' | 'y',
  ident: (el: HTMLElement) => string | undefined,
  to: (id: string, index: number) => void,
): Reorder {
  let active = false
  list.addEventListener('pointerdown', (down) => {
    if (down.button !== 0) return
    const target = down.target
    if (!(target instanceof Element) || target.closest('button, input, .rename')) return
    const el = target.closest<HTMLElement>(item)
    const id = el && ident(el)
    if (!el || !id || !list.contains(el)) return
    const start = axis === 'x' ? down.clientX : down.clientY
    let moved = false
    let index = -1
    let cancelled = false
    const others = () => [...list.querySelectorAll<HTMLElement>(item)].filter((o) => o !== el)
    const pos = (e: PointerEvent) => (axis === 'x' ? e.clientX : e.clientY)
    const mark = (found: HTMLElement[], at: number) => {
      for (const o of found) o.classList.remove('drop-before', 'drop-after')
      if (at < found.length) found[at]?.classList.add('drop-before')
      else found[found.length - 1]?.classList.add('drop-after')
    }
    // Escape gives the drag up, as in Finder: the item stays where it was when the pointer lets go.
    const onKey = (k: KeyboardEvent) => {
      if (k.key !== 'Escape' || !moved) return
      cancelled = true
      index = -1
      for (const o of list.querySelectorAll<HTMLElement>(item)) o.classList.remove('drop-before', 'drop-after')
    }
    const move = (e: PointerEvent) => {
      if (cancelled) return
      if (!moved && Math.abs(pos(e) - start) < DRAG_FROM) return
      if (!moved) {
        moved = true
        active = true
        el.setPointerCapture(down.pointerId)
        el.ownerDocument.addEventListener('keydown', onKey, true)
        el.classList.add('dragging')
        list.classList.add('reordering')
      }
      const found = others()
      const mids = found.map((o) => {
        const r = o.getBoundingClientRect()
        return axis === 'x' ? r.left + r.width / 2 : r.top + r.height / 2
      })
      index = dropIndex(mids, pos(e))
      mark(found, index)
    }
    const end = (e: PointerEvent) => {
      el.ownerDocument.removeEventListener('keydown', onKey, true)
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', end)
      el.removeEventListener('pointercancel', end)
      for (const o of list.querySelectorAll<HTMLElement>(item)) o.classList.remove('drop-before', 'drop-after', 'dragging')
      list.classList.remove('reordering')
      if (!moved) return
      // The click that follows the release is not the person choosing this item.
      const swallow = (c: Event) => c.stopPropagation()
      el.addEventListener('click', swallow, { capture: true, once: true })
      setTimeout(() => el.removeEventListener('click', swallow, { capture: true }), 0)
      active = false
      if (e.type === 'pointerup' && index >= 0) to(id, index)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', end)
    el.addEventListener('pointercancel', end)
  })
  return { active: () => active }
}
