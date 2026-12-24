// Following the pointer while something is dragged (the sidebar's edge, a divider, a section's edge).

/** Follows the pointer from `down` until it lets go of `el`. */
export function drag(el: HTMLElement, down: PointerEvent, move: (e: PointerEvent) => void, end: () => void = () => undefined): void {
  down.preventDefault()
  el.setPointerCapture(down.pointerId)
  const up = () => {
    el.removeEventListener('pointermove', move)
    el.removeEventListener('pointerup', up)
    el.removeEventListener('pointercancel', up)
    end()
  }
  el.addEventListener('pointermove', move)
  el.addEventListener('pointerup', up)
  el.addEventListener('pointercancel', up)
}
