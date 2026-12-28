// What fingers and a mouse on the picture mean on the computer: a tap is a click, a hold is a
// right click, a hold and move is a drag, a swipe scrolls, two fingers zoom and move the view.
// No timers and no page: it is fed points with their times, so it can be tested.

import type { ScreenAction, ScreenButton, ScreenModifier } from './screenApi'

/** Where the picture is on the page right now, zoom and pan included. */
export interface Box {
  left: number
  top: number
  width: number
  height: number
}

export interface Point {
  id: number
  x: number
  y: number
  time: number
  mouse?: boolean
  button?: number
  /** Keys held during a mouse press. */
  mods?: ScreenModifier[]
}

export type Gesture =
  | { kind: 'act'; action: ScreenAction }
  /** Two fingers: scale the view about (x, y) and move it by (dx, dy), all in page pixels. */
  | { kind: 'view'; scale: number; x: number; y: number; dx: number; dy: number }

export const HOLD_MS = 450
const SLOP_PX = 10
const SCROLL_PX_PER_LINE = 24
const DOUBLE_MS = 400
const DOUBLE_PX = 30

export function fraction(box: Box, x: number, y: number): { x: number; y: number } {
  const clamp = (v: number) => Math.min(1, Math.max(0, v))
  const round = (v: number) => Math.round(clamp(v) * 10_000) / 10_000
  return { x: round((x - box.left) / box.width), y: round((y - box.top) / box.height) }
}

interface Finger {
  start: Point
  last: Point
  /** When it first left the spot it went down on. */
  movedAt: number | null
}

type Mode = 'undecided' | 'scroll' | 'drag' | 'view' | 'done'

export class Gestures {
  private fingers = new Map<number, Finger>()
  private mode: Mode = 'undecided'
  private scrolledX = 0
  private scrolledY = 0
  private lastTap: { x: number; y: number; time: number; count: number } | null = null

  down(point: Point): void {
    if (this.fingers.size === 0) {
      this.mode = 'undecided'
      this.scrolledX = 0
      this.scrolledY = 0
    }
    this.fingers.set(point.id, { start: point, last: point, movedAt: null })
    if (this.fingers.size === 2 && this.mode !== 'done') this.mode = 'view'
  }

  /** Whether one finger is still resting where it went down: a hold in the making. */
  resting(): boolean {
    const [finger] = this.fingers.values()
    return this.fingers.size === 1 && this.mode === 'undecided' && finger.movedAt === null
  }

  move(point: Point, box: Box): Gesture[] {
    const finger = this.fingers.get(point.id)
    if (!finger) return []
    const before = finger.last
    if (this.mode === 'view') {
      const other = [...this.fingers.values()].find((f) => f !== finger)
      finger.last = point
      if (!other) return []
      const o = other.last
      const was = Math.hypot(before.x - o.x, before.y - o.y)
      const now = Math.hypot(point.x - o.x, point.y - o.y)
      return [
        {
          kind: 'view',
          scale: was > 0 ? now / was : 1,
          x: (point.x + o.x) / 2,
          y: (point.y + o.y) / 2,
          dx: (point.x - before.x) / 2,
          dy: (point.y - before.y) / 2,
        },
      ]
    }
    finger.last = point
    if (this.mode === 'undecided') {
      if (Math.hypot(point.x - finger.start.x, point.y - finger.start.y) < SLOP_PX) return []
      finger.movedAt = point.time
      const held = point.time - finger.start.time >= HOLD_MS
      this.mode = point.mouse || held ? 'drag' : 'scroll'
    }
    if (this.mode !== 'scroll') return []
    // The page follows the finger, as it does on the phone itself.
    const wantX = Math.trunc((finger.start.x - point.x) / SCROLL_PX_PER_LINE)
    const wantY = Math.trunc((finger.start.y - point.y) / SCROLL_PX_PER_LINE)
    const dx = wantX - this.scrolledX
    const dy = wantY - this.scrolledY
    if (dx === 0 && dy === 0) return []
    this.scrolledX = wantX
    this.scrolledY = wantY
    return [{ kind: 'act', action: { type: 'scroll', ...fraction(box, finger.start.x, finger.start.y), dx, dy } }]
  }

  up(point: Point, box: Box): Gesture[] {
    const finger = this.fingers.get(point.id)
    if (!finger) return []
    this.fingers.delete(point.id)
    const mode = this.mode
    // The second finger of a zoom leaving does not click or scroll.
    if (mode === 'view' || this.fingers.size > 0) {
      this.mode = this.fingers.size > 0 ? 'done' : 'undecided'
      return []
    }
    const button: ScreenButton = finger.start.button === 2 ? 'right' : finger.start.button === 1 ? 'middle' : 'left'
    const start = fraction(box, finger.start.x, finger.start.y)
    if (mode === 'drag') {
      const end = fraction(box, point.x, point.y)
      return [{ kind: 'act', action: { type: 'drag', ...start, to_x: end.x, to_y: end.y, button } }]
    }
    if (mode !== 'undecided') return []
    if (!point.mouse && point.time - finger.start.time >= HOLD_MS) {
      this.lastTap = null
      return [{ kind: 'act', action: { type: 'click', ...start, button: 'right' } }]
    }
    const again =
      button === 'left' &&
      this.lastTap !== null &&
      point.time - this.lastTap.time <= DOUBLE_MS &&
      Math.hypot(point.x - this.lastTap.x, point.y - this.lastTap.y) <= DOUBLE_PX
    const count = again ? Math.min(3, this.lastTap!.count + 1) : 1
    this.lastTap = button === 'left' ? { x: point.x, y: point.y, time: point.time, count } : null
    // A second tap lands where the first did, so the computer sees a double click.
    const where = again ? fraction(box, this.lastTap!.x, this.lastTap!.y) : start
    const mods = finger.start.mods?.length ? { mods: finger.start.mods } : {}
    return [{ kind: 'act', action: { type: 'click', ...where, button, ...(count > 1 ? { first: count } : {}), ...mods } }]
  }

  cancel(id: number): void {
    this.fingers.delete(id)
    this.mode = this.fingers.size > 0 ? 'done' : 'undecided'
  }
}

/** Scrolls that follow one another at one place become one, so a swipe does not queue up. */
export function addAction(queue: ScreenAction[], next: ScreenAction): ScreenAction[] {
  const last = queue[queue.length - 1]
  // Only where the pointer is going matters.
  if (next.type === 'move' && last?.type === 'move') return [...queue.slice(0, -1), next]
  if (next.type === 'scroll' && last?.type === 'scroll' && last.x === next.x && last.y === next.y) {
    return [...queue.slice(0, -1), { ...last, dx: last.dx + next.dx, dy: last.dy + next.dy }]
  }
  if (next.type === 'type' && last?.type === 'type') return [...queue.slice(0, -1), { type: 'type', text: last.text + next.text }]
  return [...queue, next]
}

const NAMED_KEYS: Record<string, string> = {
  Enter: 'return',
  Tab: 'tab',
  Escape: 'escape',
  Backspace: 'backspace',
  Delete: 'delete',
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
  Home: 'home',
  End: 'end',
  PageUp: 'pageup',
  PageDown: 'pagedown',
}

export interface Pressed {
  key: string
  metaKey: boolean
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
}

/** What a key on a real keyboard sends, or null for one that sends nothing (Shift by itself). */
export function keyAction(e: Pressed): ScreenAction | null {
  const mods = [
    ...(e.metaKey ? (['cmd'] as const) : []),
    ...(e.ctrlKey ? (['ctrl'] as const) : []),
    ...(e.altKey ? (['alt'] as const) : []),
    ...(e.shiftKey ? (['shift'] as const) : []),
  ]
  const named = NAMED_KEYS[e.key] ?? (/^F([1-9]|1[0-2])$/.test(e.key) ? e.key.toLowerCase() : null)
  if (named) return { type: 'key', key: named, mods }
  if ([...e.key].length !== 1) return null
  // Cmd Space and the like are pressed as the space bar, not typed.
  if (e.key === ' ' && (e.metaKey || e.ctrlKey)) return { type: 'key', key: 'space', mods }
  if (e.metaKey || e.ctrlKey) return { type: 'key', key: e.key.toLowerCase(), mods }
  // Shift and Option have already chosen the character.
  return { type: 'type', text: e.key }
}
