import { forwardRef, useEffect, useImperativeHandle, useMemo, useRef } from 'react'
import { t } from '~/strings'
import type { GraphData } from '~/lib/graphData'
import { neighbours } from '~/lib/graphData'
import { carried, draw, fit, hit, outrun, zoomAt, type Camera, type Colours, type Size } from '~/lib/graphDraw'
import { layout as arrange, SETTLE_PASSES } from '~/lib/graphLayout'

export interface GraphHandle {
  zoom: (factor: number) => void
  fit: () => void
  /** Brings a point to the middle, close enough to read. */
  show: (index: number) => void
  camera: () => Camera
}

interface Props {
  data: GraphData
  mask: Uint8Array
  selected: number
  /** Where to start looking, when coming back to a place left a moment ago. */
  from: Camera | null
  onSelect: (index: number) => void
  /** A tap on the point that is already chosen. */
  onOpen: (index: number) => void
}

/** Longest a settle or a frame may hold the page before it hands back. */
const SLICE_MS = 12
/** A frame slower than this, or a picture this big, is moved as it stands while a finger is on it. */
const SLOW_MS = 10
const BIG = 2500
/** How often a settling picture is drawn: drawing it costs more than moving it on. */
const SHOW_MS = 240
/** A finger that moved less than this tapped. */
const TAP_SLOP = 8
const NONE = new Set<number>()

function readColours(el: Element): Colours {
  const css = getComputedStyle(el)
  const v = (name: string) => css.getPropertyValue(name).trim()
  return {
    ground: v('--surface-000'),
    ink: v('--ink'),
    muted: v('--ink-muted'),
    note: v('--brand-blue'),
    task: v('--text-green'),
    list: v('--ink'),
    done: v('--line'),
    ring: v('--warn'),
  }
}

export const GraphCanvas = forwardRef<GraphHandle, Props>(function GraphCanvas({ data, mask, selected, from, onSelect, onOpen }, ref) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const graph = useMemo(() => ({ layout: arrange(data), joined: neighbours(data) }), [data])

  // What a frame needs, read when the frame runs so that a pan costs no React render.
  const view = useRef({
    cam: { x: 0, y: 0, k: 1 } as Camera,
    size: { w: 0, h: 0 } as Size,
    colours: null as Colours | null,
    frame: 0,
    moving: false,
    slow: false,
    moved: false,
    // The camera of the picture now on the canvas, and that picture set aside while it is moved.
    drawn: null as Camera | null,
    kept: null as Camera | null,
    copy: null as HTMLCanvasElement | null,
  })
  const props = useRef({ data, mask, selected, onSelect, onOpen, graph })
  props.current = { data, mask, selected, onSelect, onOpen, graph }

  /** Draws on the next animation frame, once, however many things asked. */
  const redraw = useRef(() => {})
  redraw.current = () => {
    const v = view.current
    if (v.frame) return
    v.frame = requestAnimationFrame(() => {
      v.frame = 0
      const el = canvas.current
      const ctx = el?.getContext('2d', { alpha: false })
      if (!el || !ctx || !v.size.w) return
      const p = props.current
      v.colours ??= readColours(el)
      const dpr = Math.min(window.devicePixelRatio || 1, 2)
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      const heavy = v.slow || p.data.nodes.length + p.data.edges.length > BIG
      if (v.moving && heavy && v.drawn) {
        // A picture too costly to draw every frame is drawn once and then slid and stretched.
        if (!v.kept) {
          v.copy ??= document.createElement('canvas')
          v.copy.width = el.width
          v.copy.height = el.height
          v.copy.getContext('2d')?.drawImage(el, 0, 0)
          v.kept = v.drawn
        }
        if (v.copy && !outrun(v.kept, v.cam, v.size)) {
          const to = carried(v.kept, v.cam, v.size)
          ctx.fillStyle = v.colours.ground
          ctx.fillRect(0, 0, v.size.w, v.size.h)
          ctx.drawImage(v.copy, to.x, to.y, v.size.w * to.scale, v.size.h * to.scale)
          return
        }
      }
      const started = performance.now()
      draw(ctx, {
        data: p.data,
        layout: p.graph.layout,
        mask: p.mask,
        cam: v.cam,
        size: v.size,
        colours: v.colours,
        selected: p.selected,
        near: p.selected >= 0 ? new Set(p.graph.joined[p.selected]) : NONE,
      })
      v.slow = performance.now() - started > SLOW_MS
      v.drawn = v.cam
      v.kept = null
    })
  }

  useImperativeHandle(
    ref,
    () => ({
      zoom(factor) {
        const v = view.current
        v.moved = true
        v.cam = zoomAt(v.cam, v.size, v.size.w / 2, v.size.h / 2, factor)
        redraw.current()
      },
      fit() {
        const v = view.current
        v.cam = fit(props.current.graph.layout, props.current.mask, v.size)
        redraw.current()
      },
      show(index) {
        const v = view.current
        const pos = props.current.graph.layout.pos
        v.moved = true
        v.cam = { x: pos[index * 2], y: pos[index * 2 + 1], k: Math.max(v.cam.k, 1.2) }
        redraw.current()
      },
      camera: () => view.current.cam,
    }),
    [],
  )

  useEffect(() => {
    redraw.current()
  }, [mask, selected])

  // The settle: a few passes at a time between frames, then nothing.
  useEffect(() => {
    let timer = 0
    const v = view.current
    // The settle gives the same picture every time, so an old camera still looks at the same place.
    v.moved = from !== null
    if (from) v.cam = from
    const follow = () => {
      // Until the person moves the picture, it stays fitted to the screen.
      if (!v.moved && v.size.w) v.cam = fit(graph.layout, props.current.mask, v.size)
      redraw.current()
    }
    let shown = performance.now()
    const step = () => {
      const started = performance.now()
      let more = true
      while (more && performance.now() - started < SLICE_MS) more = graph.layout.settle(Math.ceil(SETTLE_PASSES / 30))
      if (!more || performance.now() - shown >= SHOW_MS) {
        shown = performance.now()
        follow()
      }
      if (more) timer = window.setTimeout(step, 30)
    }
    follow()
    timer = window.setTimeout(step, 30)
    return () => window.clearTimeout(timer)
    // `from` is read once for a picture: it is where to start, not something to follow.
  }, [graph])

  useEffect(() => {
    const el = canvas.current
    if (!el) return
    const v = view.current

    const resize = () => {
      const box = el.getBoundingClientRect()
      const dpr = Math.min(window.devicePixelRatio || 1, 2)
      const first = !v.size.w
      v.size = { w: box.width, h: box.height }
      el.width = Math.round(box.width * dpr)
      el.height = Math.round(box.height * dpr)
      if (first || !v.moved) v.cam = fit(props.current.graph.layout, props.current.mask, v.size)
      redraw.current()
    }
    const watch = new ResizeObserver(resize)
    watch.observe(el)
    const theme = new MutationObserver(() => {
      v.colours = null
      redraw.current()
    })
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })

    const fingers = new Map<number, { x: number; y: number }>()
    let start = { x: 0, y: 0 }
    let tap = false
    const at = (e: PointerEvent | WheelEvent) => {
      const box = el.getBoundingClientRect()
      return { x: e.clientX - box.left, y: e.clientY - box.top }
    }
    const down = (e: PointerEvent) => {
      if (e.button > 0) return
      el.setPointerCapture(e.pointerId)
      fingers.set(e.pointerId, at(e))
      tap = fingers.size === 1
      start = at(e)
    }
    const move = (e: PointerEvent) => {
      const was = fingers.get(e.pointerId)
      if (!was) return
      const now = at(e)
      if (tap && Math.hypot(now.x - start.x, now.y - start.y) < TAP_SLOP) return
      tap = false
      v.moved = true
      v.moving = true
      const other = [...fingers].find(([id]) => id !== e.pointerId)?.[1]
      if (other) {
        // Two fingers: zoom by how far apart they are, and pan by their middle.
        const factor = Math.hypot(now.x - other.x, now.y - other.y) / Math.max(1, Math.hypot(was.x - other.x, was.y - other.y))
        v.cam = zoomAt(v.cam, v.size, (was.x + other.x) / 2, (was.y + other.y) / 2, factor)
        v.cam = { ...v.cam, x: v.cam.x - (now.x - was.x) / 2 / v.cam.k, y: v.cam.y - (now.y - was.y) / 2 / v.cam.k }
      } else {
        v.cam = { ...v.cam, x: v.cam.x - (now.x - was.x) / v.cam.k, y: v.cam.y - (now.y - was.y) / v.cam.k }
      }
      fingers.set(e.pointerId, now)
      redraw.current()
    }
    const up = (e: PointerEvent) => {
      if (!fingers.delete(e.pointerId)) return
      if (fingers.size) return
      v.moving = false
      v.kept = null
      if (tap && e.type === 'pointerup') {
        const p = props.current
        const where = at(e)
        const found = hit(p.graph.layout, p.mask, v.cam, v.size, where.x, where.y)
        if (found >= 0 && found === p.selected) p.onOpen(found)
        else p.onSelect(found)
      }
      tap = false
      redraw.current()
    }
    let settled = 0
    const wheel = (e: WheelEvent) => {
      e.preventDefault()
      const where = at(e)
      const line = e.deltaMode === 1 ? 16 : 1
      // A trackpad pinch arrives as a wheel with Ctrl held, in much smaller steps.
      const factor = Math.exp(-e.deltaY * line * (e.ctrlKey ? 0.01 : 0.0018))
      v.moved = true
      v.moving = true
      v.cam = zoomAt(v.cam, v.size, where.x, where.y, factor)
      redraw.current()
      window.clearTimeout(settled)
      settled = window.setTimeout(() => {
        v.moving = false
        v.kept = null
        redraw.current()
      }, 120)
    }

    el.addEventListener('pointerdown', down)
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
    el.addEventListener('wheel', wheel, { passive: false })
    return () => {
      watch.disconnect()
      theme.disconnect()
      window.clearTimeout(settled)
      cancelAnimationFrame(v.frame)
      v.frame = 0
      el.removeEventListener('pointerdown', down)
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
      el.removeEventListener('wheel', wheel)
    }
  }, [])

  // The picture itself cannot be read aloud; Find and the list of what is joined say the same.
  return <canvas ref={canvas} className="gr-canvas" role="img" aria-label={t('graph_picture', { points: data.nodes.length, lines: data.edges.length })} data-testid="graph-canvas" />
})
