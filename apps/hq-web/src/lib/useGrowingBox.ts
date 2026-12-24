import { useLayoutEffect, useRef, type RefObject } from 'react'

const MAX_INPUT_HEIGHT_PX = 200

/** A message box as tall as its text, up to a limit; after that it scrolls. */
export function useGrowingBox(box: RefObject<HTMLTextAreaElement | null>, value: string) {
  const lastLength = useRef(0)
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    // Growing (the usual keystroke): the content can only have got taller, so the box is not reset first.
    // The reset makes the whole page measure its layout again on every key; it is kept for text that got shorter.
    const grew = value.length >= lastLength.current
    lastLength.current = value.length
    if (!grew || !el.style.height) el.style.height = 'auto'
    el.style.height = `${Math.min(el.scrollHeight, MAX_INPUT_HEIGHT_PX)}px`
  }, [box, value])
}
