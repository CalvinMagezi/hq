// Drawing the graph on a 2D canvas: the camera, what is under a finger, and one frame. A frame
// is only drawn when something changed, lines and points go in as few canvas calls as possible,
// and what is off screen is skipped.

import { IN_LIST, LIST, NOTE, type GraphData } from './graphData'
import type { Layout } from './graphLayout'

export interface Camera {
  /** The world point at the middle of the screen. */
  x: number
  y: number
  /** Screen pixels per world unit. */
  k: number
}

export interface Size {
  w: number
  h: number
}

export const MIN_ZOOM = 0.02
export const MAX_ZOOM = 6
/** How close a tap must land, in screen pixels: a finger is wide. */
export const REACH = 22

export interface Colours {
  ground: string
  ink: string
  muted: string
  note: string
  task: string
  list: string
  done: string
  ring: string
}

export const toScreen = (cam: Camera, size: Size, x: number, y: number): [number, number] => [(x - cam.x) * cam.k + size.w / 2, (y - cam.y) * cam.k + size.h / 2]

export const toWorld = (cam: Camera, size: Size, sx: number, sy: number): [number, number] => [(sx - size.w / 2) / cam.k + cam.x, (sy - size.h / 2) / cam.k + cam.y]

/** Zooms by `factor`, keeping the world point under `(sx, sy)` where it is. */
export function zoomAt(cam: Camera, size: Size, sx: number, sy: number, factor: number): Camera {
  const k = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, cam.k * factor))
  const [wx, wy] = toWorld(cam, size, sx, sy)
  return { k, x: wx - (sx - size.w / 2) / k, y: wy - (sy - size.h / 2) / k }
}

/** The camera that shows every shown point. */
export function fit(layout: Layout, mask: Uint8Array, size: Size): Camera {
  let minX = Infinity
  let minY = Infinity
  let maxX = -Infinity
  let maxY = -Infinity
  for (let i = 0; i < mask.length; i++) {
    if (!mask[i]) continue
    const x = layout.pos[i * 2]
    const y = layout.pos[i * 2 + 1]
    minX = Math.min(minX, x)
    maxX = Math.max(maxX, x)
    minY = Math.min(minY, y)
    maxY = Math.max(maxY, y)
  }
  if (minX > maxX) return { x: 0, y: 0, k: 1 }
  const k = Math.min((size.w * 0.9) / Math.max(1, maxX - minX), (size.h * 0.9) / Math.max(1, maxY - minY), 1.5)
  return { x: (minX + maxX) / 2, y: (minY + maxY) / 2, k: Math.max(MIN_ZOOM, k) }
}

/** A point's drawn radius in screen pixels: bigger when better connected, and with the zoom. */
export function radius(degree: number, k: number): number {
  return Math.min(22, Math.max(1.4, (3 + Math.sqrt(degree)) * Math.pow(k, 0.65)))
}

/** The shown point nearest to `(sx, sy)` within a finger's reach, or -1. */
export function hit(layout: Layout, mask: Uint8Array, cam: Camera, size: Size, sx: number, sy: number): number {
  let best = -1
  let bestDist = Infinity
  for (let i = 0; i < mask.length; i++) {
    if (!mask[i]) continue
    const [x, y] = toScreen(cam, size, layout.pos[i * 2], layout.pos[i * 2 + 1])
    const dist = Math.hypot(x - sx, y - sy) - radius(layout.degree[i], cam.k)
    if (dist < bestDist && dist <= REACH) {
      best = i
      bestDist = dist
    }
  }
  return best
}

export interface Frame {
  data: GraphData
  layout: Layout
  mask: Uint8Array
  cam: Camera
  size: Size
  colours: Colours
  selected: number
  /** The selected point's neighbours. */
  near: Set<number>
}

/** Where a picture drawn for `was` lands on a screen now looking through `now`. */
export function carried(was: Camera, now: Camera, size: Size): { x: number; y: number; scale: number } {
  const scale = now.k / was.k
  return { scale, x: (size.w / 2) * (1 - scale) + (was.x - now.x) * now.k, y: (size.h / 2) * (1 - scale) + (was.y - now.y) * now.k }
}

/** Whether a moved picture has gone too far to stand in: too much bare edge, or too blurred. */
export function outrun(was: Camera, now: Camera, size: Size): boolean {
  const { x, y, scale } = carried(was, now, size)
  if (scale > 2 || scale < 0.5) return true
  // How far the middle of the old picture is from the middle of the screen.
  return Math.abs(x + ((scale - 1) * size.w) / 2) > size.w * 0.4 || Math.abs(y + ((scale - 1) * size.h) / 2) > size.h * 0.4
}

const MAX_LABELS = 70
const LABEL_CHARS = 32
const clip = (s: string) => (s.length > LABEL_CHARS ? `${s.slice(0, LABEL_CHARS - 1)}…` : s)

export function draw(ctx: CanvasRenderingContext2D, f: Frame): void {
  const { data, layout, mask, cam, size, colours, selected, near } = f
  ctx.globalAlpha = 1
  ctx.fillStyle = colours.ground
  ctx.fillRect(0, 0, size.w, size.h)

  const n = data.nodes.length
  const screen = new Float32Array(n * 2)
  const seen = new Uint8Array(n)
  for (let i = 0; i < n; i++) {
    const [x, y] = toScreen(cam, size, layout.pos[i * 2], layout.pos[i * 2 + 1])
    screen[i * 2] = x
    screen[i * 2 + 1] = y
    seen[i] = mask[i] && x > -30 && x < size.w + 30 && y > -30 && y < size.h + 30 ? 1 : 0
  }

  const line = (a: number, b: number) => {
    ctx.moveTo(screen[a * 2], screen[a * 2 + 1])
    ctx.lineTo(screen[b * 2], screen[b * 2 + 1])
  }

  ctx.lineWidth = 1
  ctx.strokeStyle = colours.muted
  // Links first, then the faint lines that only say which list a task is in.
  for (const [inList, alpha] of [
    [false, 0.34],
    [true, 0.13],
  ] as const) {
    ctx.globalAlpha = selected >= 0 ? alpha * 0.4 : alpha
    ctx.beginPath()
    for (const [a, b, kind] of data.edges) {
      if ((kind === IN_LIST) !== inList || !mask[a] || !mask[b]) continue
      // A line with both ends off the same side of the screen cannot be seen.
      const ax = screen[a * 2]
      const ay = screen[a * 2 + 1]
      const bx = screen[b * 2]
      const by = screen[b * 2 + 1]
      if ((ax < 0 && bx < 0) || (ax > size.w && bx > size.w) || (ay < 0 && by < 0) || (ay > size.h && by > size.h)) continue
      line(a, b)
    }
    ctx.stroke()
  }

  // Points, one path per colour and strength.
  const batches = new Map<string, number[]>()
  for (let i = 0; i < n; i++) {
    if (!seen[i]) continue
    const [kind, , , , done] = data.nodes[i]
    const colour = done ? colours.done : kind === NOTE ? colours.note : kind === LIST ? colours.list : colours.task
    const dim = selected >= 0 && i !== selected && !near.has(i)
    const key = `${colour}|${dim ? 0.25 : 1}`
    const batch = batches.get(key)
    if (batch) batch.push(i)
    else batches.set(key, [i])
  }
  for (const [key, batch] of batches) {
    const [colour, alpha] = key.split('|')
    ctx.fillStyle = colour
    ctx.globalAlpha = Number(alpha)
    ctx.beginPath()
    for (const i of batch) {
      const r = radius(layout.degree[i], cam.k)
      const x = screen[i * 2]
      const y = screen[i * 2 + 1]
      // Below two pixels a square looks the same as a circle and costs far less.
      if (r < 2) ctx.rect(x - r, y - r, r * 2, r * 2)
      else {
        ctx.moveTo(x + r, y)
        ctx.arc(x, y, r, 0, Math.PI * 2)
      }
    }
    ctx.fill()
  }

  if (selected >= 0 && mask[selected]) {
    ctx.globalAlpha = 0.9
    ctx.strokeStyle = colours.ring
    ctx.lineWidth = 1.5
    ctx.beginPath()
    for (const other of near) if (mask[other]) line(selected, other)
    ctx.stroke()
    ctx.lineWidth = 3
    ctx.beginPath()
    ctx.arc(screen[selected * 2], screen[selected * 2 + 1], radius(layout.degree[selected], cam.k) + 4, 0, Math.PI * 2)
    ctx.stroke()
  }

  labels(ctx, f, screen, seen)
  ctx.globalAlpha = 1
}

/** Folder and list names from far away; titles, best-connected first, from close up. */
function labels(ctx: CanvasRenderingContext2D, f: Frame, screen: Float32Array, seen: Uint8Array) {
  const { data, layout, cam, size, colours, selected, near } = f
  const taken: [number, number, number, number][] = []
  const write = (text: string, x: number, y: number, font: string, colour: string, force = false) => {
    ctx.font = font
    const w = ctx.measureText(text).width
    const box: [number, number, number, number] = [x - w / 2 - 3, y - 8, x + w / 2 + 3, y + 8]
    if (!force && taken.some((t) => box[0] < t[2] && box[2] > t[0] && box[1] < t[3] && box[3] > t[1])) return false
    taken.push(box)
    ctx.globalAlpha = 0.85
    ctx.fillStyle = colours.ground
    ctx.fillRect(box[0], box[1], box[2] - box[0], box[3] - box[1])
    ctx.globalAlpha = 1
    ctx.fillStyle = colour
    ctx.fillText(text, x, y)
    return true
  }
  ctx.textAlign = 'center'
  ctx.textBaseline = 'middle'

  const title = '12px "Clear Sans", sans-serif'
  const under = (i: number) => screen[i * 2 + 1] + radius(layout.degree[i], cam.k) + 10
  if (selected >= 0 && seen[selected]) {
    write(clip(data.nodes[selected][2]), screen[selected * 2], under(selected), `bold ${title}`, colours.ink, true)
    let count = 0
    for (const i of near) {
      if (count >= 24) break
      if (seen[i] && write(clip(data.nodes[i][2]), screen[i * 2], under(i), title, colours.ink)) count++
    }
  }

  if (cam.k < 0.7) {
    // Groups with a drawn point, so a hidden kind leaves no name behind.
    const drawn = new Set<number>()
    data.nodes.forEach((node, i) => f.mask[i] && drawn.add(node[3]))
    let count = 0
    // The discs come biggest first.
    for (const disc of layout.discs) {
      const name = data.groups[disc.group]
      if (!name || !drawn.has(disc.group) || disc.r * cam.k < 18 || count >= 30) continue
      const [x, y] = toScreen(cam, size, disc.x, disc.y)
      if (x < 0 || x > size.w || y < 0 || y > size.h) continue
      if (write(clip(name.split('/').pop() ?? name), x, y, `bold ${title}`, colours.muted)) count++
    }
    return
  }

  const order: number[] = []
  for (let i = 0; i < seen.length; i++) if (seen[i] && i !== selected) order.push(i)
  order.sort((a, b) => layout.degree[b] - layout.degree[a])
  let count = 0
  for (const i of order) {
    if (count >= MAX_LABELS) break
    if (selected >= 0 && !near.has(i)) continue
    if (write(clip(data.nodes[i][2]), screen[i * 2], under(i), title, colours.muted)) count++
  }
}
