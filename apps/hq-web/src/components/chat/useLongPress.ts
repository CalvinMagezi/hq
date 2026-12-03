import { useRef } from 'react'

/** How long a finger rests on a message before the sheet for it opens. */
export const HOLD_MS = 450
/** A finger that drifts further than this is swiping or scrolling, not holding. */
export const HOLD_SLOP_PX = 8

/** Whether a finger moved far enough from where it landed to be a swipe or a scroll. Pure, so the rule is tested without a browser. */
export function holdBroken(dx: number, dy: number): boolean {
  return Math.hypot(dx, dy) > HOLD_SLOP_PX
}

/**
 * Press and hold a message on a touch screen to open its sheet. A mouse or pen does nothing: a desktop has the row
 * of buttons. The timer is kept in a ref, so holding never re-renders the chat.
 */
export function useLongPress(onHold: (() => void) | undefined) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const from = useRef<{ x: number; y: number } | null>(null)
  const stop = () => {
    if (timer.current) clearTimeout(timer.current)
    timer.current = null
    from.current = null
  }
  if (!onHold) return {}
  return {
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.pointerType !== 'touch') return
      stop()
      from.current = { x: e.clientX, y: e.clientY }
      timer.current = setTimeout(() => {
        stop()
        navigator.vibrate?.(10)
        onHold()
      }, HOLD_MS)
    },
    onPointerMove: (e: React.PointerEvent<HTMLElement>) => {
      const s = from.current
      if (s && holdBroken(e.clientX - s.x, e.clientY - s.y)) stop()
    },
    onPointerUp: stop,
    onPointerCancel: stop,
    // The long press of a touch screen also asks for the browser's own menu; the sheet is the menu.
    onContextMenu: (e: React.MouseEvent<HTMLElement>) => {
      if (from.current || timer.current) e.preventDefault()
    },
  }
}

/** Runs both handlers of each name, so two gestures can share one message. */
export function mergeHandlers<T extends Record<string, ((e: never) => void) | undefined>>(a: T, b: T): T {
  const out: Record<string, (e: never) => void> = {}
  for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
    const fa = a[key]
    const fb = b[key]
    out[key] = (e) => {
      fa?.(e)
      fb?.(e)
    }
  }
  return out as T
}
