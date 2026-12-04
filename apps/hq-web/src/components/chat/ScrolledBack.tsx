import { useEffect, useState, type RefObject } from 'react'
import { t } from '~/strings'

const NEAR_END = 200
const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString()

/** The date of the first row in view, when the reader is deep in old history and it is not today's. Null otherwise. */
export function dateInView(scroller: HTMLElement): number | null {
  if (scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < NEAR_END) return null
  const top = scroller.getBoundingClientRect().top
  for (const node of scroller.querySelectorAll<HTMLElement>('[data-at]')) {
    if (node.getBoundingClientRect().bottom > top + 8) {
      const at = Number(node.dataset.at)
      return Number.isFinite(at) && !sameDay(at, Date.now()) ? at : null
    }
  }
  return null
}

/** "12 November · scrolled back" (T-Phone-Settled): says which day the reader is on while reading old history. A sighted aid only. */
export function ScrolledBack({ scrollRef, enabled }: { scrollRef: RefObject<HTMLDivElement | null>; enabled: boolean }) {
  const [at, setAt] = useState<number | null>(null)
  useEffect(() => {
    const scroller = scrollRef.current
    if (!scroller || !enabled) return
    let frame = 0
    const read = () => {
      frame = 0
      setAt(dateInView(scroller))
    }
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(read)
    }
    scroller.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      scroller.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
    }
  }, [scrollRef, enabled])
  if (at === null) return null
  const date = new Date(at).toLocaleDateString([], { day: 'numeric', month: 'long' })
  return (
    <span className="a-cap hq-scrolled" aria-hidden="true">
      {t('topic_scrolled_back', { date })}
    </span>
  )
}
