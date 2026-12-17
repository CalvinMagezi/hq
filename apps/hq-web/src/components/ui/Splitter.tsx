import { useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'

/** A step of the arrow keys, and the bigger step with Shift held. */
export const SPLIT_STEP = 16
export const SPLIT_BIG_STEP = 64

/** Keeps `px` between `min` and `max`, whole pixels. A `max` below `min` gives `min`. */
export function clampWidth(px: number, min: number, max: number): number {
  if (!Number.isFinite(px)) return min
  return Math.round(Math.max(min, Math.min(Math.max(min, max), px)))
}

/**
 * The width a key press asks for, or null for a key the splitter ignores. `grows` is the side the
 * pane grows toward when the arrow points at it: a pane on the left of its handle grows on Right.
 */
export function widthForKey(key: string, shift: boolean, width: number, min: number, max: number, grows: 'right' | 'left'): number | null {
  const step = shift ? SPLIT_BIG_STEP : SPLIT_STEP
  const sign = grows === 'right' ? 1 : -1
  if (key === 'ArrowRight') return clampWidth(width + step * sign, min, max)
  if (key === 'ArrowLeft') return clampWidth(width - step * sign, min, max)
  if (key === 'Home') return clampWidth(min, min, max)
  if (key === 'End') return clampWidth(max, min, max)
  return null
}

export interface SplitterProps {
  /** What the handle resizes, for the screen reader ("Folders pane"). */
  label: string
  /** The pane's width in pixels as last set; used for the screen reader and when `measure` is not given. */
  width: number
  /** The pane's width on screen right now, read when a drag or a key press starts. Lets a pane that follows a style rule be resized from where it is. */
  measure?: () => number
  min: number
  /** Read on every move, so the limit can follow the window. */
  max: () => number
  /** Which side of the handle the pane sits on: a left pane grows when the handle moves right. */
  pane: 'left' | 'right'
  /** Called while dragging and on each key press. */
  onChange: (px: number) => void
  /** Called once when a drag ends, so the width can be saved then and not on every move. */
  onCommit?: (px: number) => void
  /** Double click or Enter: back to the default. */
  onReset: () => void
  className?: string
}

/**
 * A thin handle between two panes: drag it, or focus it and use the arrow keys (Shift for bigger steps,
 * Home and End for the limits, Enter or a double click for the default). It positions itself through
 * `className`; this file knows nothing about where it sits.
 */
export function Splitter({ label, width, measure, min, max, pane, onChange, onCommit, onReset, className }: SplitterProps) {
  const drag = useRef<{ x: number; start: number; last: number } | null>(null)
  const [dragging, setDragging] = useState(false)
  const grows = pane === 'left' ? 'right' : 'left'
  const upper = max()

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId)
    const start = measure?.() ?? width
    drag.current = { x: e.clientX, start, last: start }
    setDragging(true)
  }
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current
    if (!d) return
    const dx = (e.clientX - d.x) * (grows === 'right' ? 1 : -1)
    const next = clampWidth(d.start + dx, min, max())
    if (next === d.last) return
    d.last = next
    onChange(next)
  }
  const end = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current
    if (!d) return
    drag.current = null
    setDragging(false)
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId)
    onCommit?.(d.last)
  }
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'Enter') {
      e.preventDefault()
      onReset()
      return
    }
    const next = widthForKey(e.key, e.shiftKey, measure?.() ?? width, min, max(), grows)
    if (next === null) return
    e.preventDefault()
    onChange(next)
    onCommit?.(next)
  }

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={Math.round(width)}
      aria-valuemin={min}
      aria-valuemax={Math.max(min, upper)}
      tabIndex={0}
      className={['hq-split', dragging ? 'is-dragging' : '', className ?? ''].filter(Boolean).join(' ')}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
    />
  )
}

/** A saved width that is not a sensible number is ignored. */
export function acceptWidth(v: unknown): boolean {
  return typeof v === 'number' && Number.isFinite(v) && 100 <= v && v <= 2000
}
