// The live view of a screen: what each look asks for, how soon the next one follows, and how the parts that changed are
// painted over what is already there (crates/hq-screen/src/live.rs).
import type { ScreenPicture } from './screenApi'

/** How long the computer may hold a look until something changes. */
export const WAIT_MS = 5000
/** Between two looks of a live computer that is changing: as it is, and saving data. */
const LIVE_GAP_MS = 80
const SAVER_GAP_MS = 600
/** The most picture taken in while a screen keeps changing, in bytes a millisecond: a video playing there must not eat a data bundle. */
const LIVE_PACE = 400
const SAVER_PACE = 60
/** A computer too old for the live view answers at once, so the page does the waiting. */
const BUSY_MS = 200
const STILL_MS = 1200

/** How sharp a picture to ask for, for a stage this many device pixels wide. Saving data caps the width and the quality. */
export function lookSize(width: number, zoomed: boolean, saver: boolean): { max_width: number; quality?: number } {
  const wanted = Math.round((width * (zoomed ? 2 : 1)) / 200) * 200
  const most = saver ? (zoomed ? 1600 : 800) : 2560
  return { max_width: Math.min(most, Math.max(800, wanted)), ...(saver ? { quality: 35 } : {}) }
}

export function gapMs(got: Pick<ScreenPicture, 'live' | 'unchanged'>, saver: boolean, bytes = 0): number {
  const least = !got.live ? (got.unchanged ? STILL_MS : BUSY_MS) : saver ? SAVER_GAP_MS : LIVE_GAP_MS
  return Math.max(least, Math.round(bytes / (saver ? SAVER_PACE : LIVE_PACE)))
}

/** The bytes of picture in one answer, as they travelled. */
export function receivedBytes(got: Pick<ScreenPicture, 'jpeg_b64' | 'patches'>): number {
  return (got.jpeg_b64?.length ?? 0) + (got.patches ?? []).reduce((sum, p) => sum + p.jpeg_b64.length, 0)
}

export const megabytes = (bytes: number) => (bytes / 1_000_000).toFixed(bytes < 10_000_000 ? 1 : 0)

const SAVER_KEY = 'hq-screen-saver'

/** What was chosen last time, or else what the browser says about saving data. */
export function savedSaver(): boolean {
  try {
    const chosen = window.localStorage.getItem(SAVER_KEY)
    if (chosen) return chosen === '1'
    return (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData === true
  } catch {
    return false
  }
}

export function keepSaver(on: boolean): void {
  try {
    window.localStorage.setItem(SAVER_KEY, on ? '1' : '0')
  } catch {
    // Private browsing: the choice lasts as long as the page.
  }
}

/** The bytes of a base64 string. A plain loop: `Uint8Array.from` with a mapping took twenty times as long on a whole screen. */
export function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const raw = atob(text)
  const bytes = new Uint8Array(raw.length)
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i)
  return bytes
}

const bitmap = (jpeg_b64: string) => createImageBitmap(new Blob([fromBase64(jpeg_b64)], { type: 'image/jpeg' }))

/**
 * Paints an answer onto the canvas. False when its parts cannot go on what is there, so the whole picture has to be asked
 * for again. Every part is decoded before the first is painted, so the picture never shows half changed.
 */
export async function paint(canvas: HTMLCanvasElement, got: ScreenPicture, decode: (b64: string) => Promise<ImageBitmap> = bitmap): Promise<boolean> {
  if (got.unchanged) return true
  const parts = got.jpeg_b64 ? [{ x: 0, y: 0, jpeg_b64: got.jpeg_b64 }] : (got.patches ?? [])
  if (!got.jpeg_b64 && (canvas.width !== got.width || canvas.height !== got.height)) return false
  const images = await Promise.all(parts.map((p) => decode(p.jpeg_b64)))
  if (got.jpeg_b64) {
    canvas.width = got.width
    canvas.height = got.height
  }
  const context = canvas.getContext('2d')
  if (!context) return false
  images.forEach((image, at) => {
    context.drawImage(image, parts[at]!.x, parts[at]!.y)
    image.close()
  })
  return true
}
