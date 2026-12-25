// The owner's saved signature (`/api/signature`). It is drawn or photographed by them, and HQ stamps it on a form only when they ask
// it to sign (docs/PDF_FORMS.md).

import { hqFetch, hqJson } from './hqAuth'

/** The card id in `meta.settings_cards` that draws the signature pad. */
export const SIGNATURE_CARD = 'signature'
const PATH = '/api/signature'

export type Point = [number, number]

export type Signature =
  | { kind: 'strokes'; width: number; height: number; strokes: Point[][] }
  | { kind: 'image'; png: string }

/** The pad's own size; strokes are kept in these units however large it is drawn. */
export const PAD = { width: 600, height: 200 }

/** Where a pointer is on the pad, in pad units, to one decimal and never outside it. */
export function padPoint(clientX: number, clientY: number, box: { left: number; top: number; width: number; height: number }): Point {
  const to = (v: number, size: number) => Math.round(Math.min(size, Math.max(0, v)) * 10) / 10
  return [to(((clientX - box.left) / box.width) * PAD.width, PAD.width), to(((clientY - box.top) / box.height) * PAD.height, PAD.height)]
}

/** An SVG path through the points of one stroke; a single point is a dot. */
export function strokePath(stroke: Point[]): string {
  if (stroke.length === 0) return ''
  const [[x, y], ...rest] = stroke
  if (rest.length === 0) return `M${x} ${y}h0.1`
  return `M${x} ${y}` + rest.map(([a, b]) => `L${a} ${b}`).join('')
}

/** The box around the ink with a little room, so a saved signature fills its preview. */
export function inkBox(strokes: Point[][]): string {
  const points = strokes.flat()
  if (points.length === 0) return `0 0 ${PAD.width} ${PAD.height}`
  const xs = points.map((p) => p[0])
  const ys = points.map((p) => p[1])
  const left = Math.min(...xs) - 8
  const top = Math.min(...ys) - 8
  return `${left} ${top} ${Math.max(...xs) - left + 8} ${Math.max(...ys) - top + 8}`
}

const isPoint = (p: unknown): p is Point => Array.isArray(p) && p.length === 2 && p.every((n) => typeof n === 'number' && Number.isFinite(n))

/** What HQ answered, or null when nothing readable is saved. */
export function toSignature(raw: unknown): Signature | null {
  const s = (raw as { signature?: Record<string, unknown> } | null)?.signature
  if (!s) return null
  if (s.kind === 'image' && typeof s.png === 'string' && /^[A-Za-z0-9+/=\s]+$/.test(s.png)) return { kind: 'image', png: s.png }
  if (s.kind === 'strokes' && Array.isArray(s.strokes) && typeof s.width === 'number' && typeof s.height === 'number') {
    const strokes = s.strokes.filter((stroke): stroke is Point[] => Array.isArray(stroke) && stroke.every(isPoint))
    return { kind: 'strokes', width: s.width, height: s.height, strokes }
  }
  return null
}

export async function readSignature(): Promise<Signature | null> {
  return toSignature(await hqJson<unknown>(PATH))
}

export async function saveStrokes(strokes: Point[][]): Promise<Signature | null> {
  return toSignature(await hqJson<unknown>(PATH, 'PUT', { kind: 'strokes', ...PAD, strokes }))
}

export async function savePhoto(file: Blob): Promise<Signature | null> {
  const res = await hqFetch(`${PATH}/photo`, { method: 'POST', headers: { 'Content-Type': file.type || 'application/octet-stream' }, body: file })
  if (!res.ok) throw new Error(((await res.json().catch(() => null)) as { error?: string } | null)?.error ?? String(res.status))
  return toSignature(await res.json())
}

export async function removeSignature(): Promise<void> {
  const res = await hqFetch(PATH, { method: 'DELETE' })
  if (!res.ok) throw new Error(String(res.status))
}
