import { useRef } from 'react'

/** How far a finger must drag a message to the right before letting go replies to it. */
export const SWIPE_REPLY_PX = 56
/** The furthest the message follows the finger. */
const MAX_DRAG_PX = 80
/** A drag that starts this far off horizontal is a scroll, and is left alone. */
const SCROLL_SLOPE = 1

/**
 * Whether a drag from (0,0) to (dx,dy) has gone far enough to the right, and flat enough, to reply.
 * Pure, so the rule is tested without a browser.
 */
export function swipeReplies(dx: number, dy: number): boolean {
  return dx >= SWIPE_REPLY_PX && Math.abs(dy) * SCROLL_SLOPE < dx
}

/**
 * Swipe a message to the right to reply to it, on touch screens only. The message follows the finger
 * through a style write on the element, not React state, so a drag never re-renders the chat: a
 * low-end phone keeps scrolling smoothly. A mouse or pen does nothing; the Reply button is there.
 */
export function useSwipeToReply(onReply: (() => void) | undefined) {
  const start = useRef<{ x: number; y: number; id: number } | null>(null)
  const locked = useRef<'swipe' | 'scroll' | null>(null)

  const reset = (el: HTMLElement) => {
    start.current = null
    locked.current = null
    el.style.transform = ''
    el.style.transition = 'transform 120ms ease-out'
  }

  if (!onReply) return {}
  return {
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.pointerType !== 'touch') return
      start.current = { x: e.clientX, y: e.clientY, id: e.pointerId }
      locked.current = null
      e.currentTarget.style.transition = ''
    },
    onPointerMove: (e: React.PointerEvent<HTMLElement>) => {
      const s = start.current
      if (!s || s.id !== e.pointerId) return
      const dx = e.clientX - s.x
      const dy = e.clientY - s.y
      if (!locked.current && (Math.abs(dx) > 8 || Math.abs(dy) > 8)) {
        locked.current = dx > 0 && Math.abs(dx) > Math.abs(dy) * SCROLL_SLOPE ? 'swipe' : 'scroll'
      }
      if (locked.current !== 'swipe') return
      e.currentTarget.style.transform = `translateX(${Math.min(Math.max(dx, 0), MAX_DRAG_PX)}px)`
    },
    onPointerUp: (e: React.PointerEvent<HTMLElement>) => {
      const s = start.current
      const el = e.currentTarget
      if (s && locked.current === 'swipe' && swipeReplies(e.clientX - s.x, e.clientY - s.y)) {
        navigator.vibrate?.(10)
        onReply()
      }
      reset(el)
    },
    onPointerCancel: (e: React.PointerEvent<HTMLElement>) => reset(e.currentTarget),
  }
}
