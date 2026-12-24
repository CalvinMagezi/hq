import { useEffect, useRef } from 'react'
import { t } from '~/strings'

/** How far below the edge of the list the next rows are drawn, so scrolling does not reach the end first. */
const AHEAD = '1200px'

function scroller(el: HTMLElement): HTMLElement | null {
  for (let at = el.parentElement; at; at = at.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(at).overflowY)) return at
  }
  return null
}

/** The end of a long list that is not drawn yet: it draws more as it comes near, and is a button for anyone not scrolling. */
export function MoreRows({ left, onMore }: { left: number; onMore: () => void }) {
  const ref = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const el = ref.current
    if (!el || typeof IntersectionObserver === 'undefined') return
    const near = new IntersectionObserver((seen) => seen.some((s) => s.isIntersecting) && onMore(), { root: scroller(el), rootMargin: AHEAD })
    near.observe(el)
    return () => near.disconnect()
    // Watched afresh after each step: an end that is still near draws the next one.
  }, [left, onMore])
  return (
    <button ref={ref} type="button" className="a-btn compact quiet" onClick={onMore}>
      {t('tasks_show_more', { n: left })}
    </button>
  )
}
