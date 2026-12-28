// The mouse on the Screen page's picture: wheel and trackpad scroll, pinch to zoom, and a resting pointer that moves the
// computer's own, so its hover menus open.
import { useEffect, useRef, type RefObject } from 'react'
import type { ScreenAction } from '~/lib/screenApi'
import { fraction } from '~/lib/screenGestures'
import { Wheel } from '~/lib/screenDesk'

/** How long the pointer rests before the computer's follows it. */
const REST_MS = 350

export interface DeskMouse {
  stage: RefObject<HTMLElement | null>
  image: RefObject<HTMLCanvasElement | null>
  send: (action: ScreenAction) => void
  /** Scales the view about a point of the page. */
  zoom: (scale: number, x: number, y: number) => void
  /** The computer has a pointer that can rest over things. */
  hovers: boolean
}

export function useScreenDesk(mouse: DeskMouse) {
  const latest = useRef(mouse)
  latest.current = mouse
  const { stage, image } = mouse

  useEffect(() => {
    const el = stage.current
    if (!el) return
    const wheel = new Wheel()
    let rest: number | undefined
    let pinched = 1
    const calm = () => window.clearTimeout(rest)
    const at = (x: number, y: number) => {
      const box = image.current?.getBoundingClientRect()
      return box && box.width > 0 ? fraction(box, x, y) : null
    }
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      // A trackpad pinch arrives as a wheel with Ctrl held (WebKit sends gesture events instead).
      if (e.ctrlKey) {
        latest.current.zoom(Math.exp(-e.deltaY / 100), e.clientX, e.clientY)
        return
      }
      const lines = wheel.add(e)
      const where = lines && at(e.clientX, e.clientY)
      if (lines && where) latest.current.send({ type: 'scroll', ...where, ...lines })
    }
    const onPinch = (e: Event) => {
      e.preventDefault()
      const g = e as Event & { scale: number; clientX: number; clientY: number }
      if (e.type === 'gesturechange') latest.current.zoom(g.scale / pinched, g.clientX, g.clientY)
      pinched = e.type === 'gesturestart' ? 1 : g.scale
    }
    const onMove = (e: PointerEvent) => {
      calm()
      // Only once the picture has been clicked: passing over it on the way elsewhere moves nothing.
      if (e.pointerType !== 'mouse' || e.buttons !== 0 || !latest.current.hovers || document.activeElement !== el) return
      const { clientX, clientY } = e
      rest = window.setTimeout(() => {
        const where = at(clientX, clientY)
        if (where && document.activeElement === el) latest.current.send({ type: 'move', ...where })
      }, REST_MS)
    }
    const quiet = (e: Event) => e.preventDefault()
    const pinches = ['gesturestart', 'gesturechange', 'gestureend']
    el.addEventListener('wheel', onWheel, { passive: false })
    el.addEventListener('contextmenu', quiet)
    el.addEventListener('pointermove', onMove)
    el.addEventListener('pointerdown', calm)
    el.addEventListener('pointerleave', calm)
    for (const name of pinches) el.addEventListener(name, onPinch, { passive: false })
    return () => {
      calm()
      el.removeEventListener('wheel', onWheel)
      el.removeEventListener('contextmenu', quiet)
      el.removeEventListener('pointermove', onMove)
      el.removeEventListener('pointerdown', calm)
      el.removeEventListener('pointerleave', calm)
      for (const name of pinches) el.removeEventListener(name, onPinch)
    }
  }, [stage, image])
}
