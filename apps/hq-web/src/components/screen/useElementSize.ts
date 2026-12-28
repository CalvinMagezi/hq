import { useLayoutEffect, useState, type RefObject } from 'react'
import type { Size } from '~/lib/screenView'

/** An element's inside size, kept as the keyboard opens and the phone turns. */
export function useElementSize(element: RefObject<HTMLElement | null>): Size {
  const [size, setSize] = useState<Size>({ width: 0, height: 0 })
  useLayoutEffect(() => {
    const el = element.current
    if (!el) return
    const read = () => setSize((was) => (was.width === el.clientWidth && was.height === el.clientHeight ? was : { width: el.clientWidth, height: el.clientHeight }))
    read()
    if (typeof ResizeObserver === 'undefined') return
    const watch = new ResizeObserver(read)
    watch.observe(el)
    return () => watch.disconnect()
  }, [element])
  return size
}
