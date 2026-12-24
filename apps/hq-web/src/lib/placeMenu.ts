/** Room kept between a menu and the edge of the window, and between it and its button. */
const EDGE = 8
const GAP = 4

export interface MenuPlace {
  left: number
  top: number
  maxHeight: number
}

/**
 * Where a menu goes in the window: under its button, or above it when there is more room there,
 * and never past an edge. `end` lines up the right sides, `start` the left ones.
 */
export function placeMenu(
  button: Pick<DOMRect, 'left' | 'right' | 'top' | 'bottom'>,
  menu: { width: number; height: number },
  view: { width: number; height: number },
  align: 'start' | 'end',
): MenuPlace {
  const wanted = align === 'end' ? button.right - menu.width : button.left
  const left = Math.max(EDGE, Math.min(wanted, view.width - menu.width - EDGE))
  const below = view.height - button.bottom - GAP - EDGE
  const above = button.top - GAP - EDGE
  if (menu.height <= below || below >= above) return { left, top: button.bottom + GAP, maxHeight: Math.max(0, below) }
  return { left, top: button.top - GAP - Math.min(menu.height, above), maxHeight: above }
}
