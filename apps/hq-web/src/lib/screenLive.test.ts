import { describe, expect, test } from 'bun:test'
import type { ScreenPicture } from './screenApi'
import { fromBase64, gapMs, lookSize, megabytes, paint, receivedBytes } from './screenLive'

const answer = (more: Partial<ScreenPicture>): ScreenPicture => ({ display: 0, width: 640, height: 400, etag: 'l1', unchanged: false, live: true, ...more })

function canvas(width = 0, height = 0) {
  const drawn: [number, number][] = []
  const el = { width, height, getContext: () => ({ drawImage: (_: unknown, x: number, y: number) => drawn.push([x, y]) }) }
  return { el: el as unknown as HTMLCanvasElement, drawn }
}

const decode = async () => ({ close: () => {} }) as ImageBitmap

describe('the live view', () => {
  test('asks for less when saving data', () => {
    expect(lookSize(1080, false, false)).toEqual({ max_width: 1000 })
    expect(lookSize(2400, true, false)).toEqual({ max_width: 2560 })
    expect(lookSize(2400, false, true)).toEqual({ max_width: 800, quality: 35 })
    expect(lookSize(2400, true, true)).toEqual({ max_width: 1600, quality: 35 })
    expect(lookSize(300, false, true)).toEqual({ max_width: 800, quality: 35 })
  })

  test('follows a live computer closely and an old one as before', () => {
    expect(gapMs({ live: true, unchanged: false }, false)).toBe(80)
    expect(gapMs({ live: true, unchanged: true }, true)).toBe(600)
    expect(gapMs({ unchanged: true }, false)).toBe(1200)
    expect(gapMs({ unchanged: false }, false)).toBe(200)
    // A screen that keeps changing all over is slowed to what it costs.
    expect(gapMs({ live: true, unchanged: false }, false, 200_000)).toBe(500)
    expect(gapMs({ live: true, unchanged: false }, true, 90_000)).toBe(1500)
  })

  test('counts what arrived', () => {
    expect(receivedBytes({ jpeg_b64: 'abcd' })).toBe(4)
    expect(receivedBytes({ patches: [{ x: 0, y: 0, jpeg_b64: 'ab' }, { x: 64, y: 0, jpeg_b64: 'abc' }] })).toBe(5)
    expect(megabytes(1_240_000)).toBe('1.2')
  })

  test('paints a whole picture, then only the changed parts over it', async () => {
    const { el, drawn } = canvas()
    expect(await paint(el, answer({ jpeg_b64: 'x' }), decode)).toBe(true)
    expect([el.width, el.height]).toEqual([640, 400])
    expect(await paint(el, answer({ patches: [{ x: 64, y: 128, jpeg_b64: 'y' }] }), decode)).toBe(true)
    expect(drawn).toEqual([[0, 0], [64, 128]])
  })

  test('asks again when the parts do not fit what is there', async () => {
    const { el, drawn } = canvas(100, 100)
    expect(await paint(el, answer({ patches: [{ x: 0, y: 0, jpeg_b64: 'y' }] }), decode)).toBe(false)
    expect(drawn).toEqual([])
  })
})

test('base64 is read back byte for byte', () => {
  expect([...fromBase64(btoa(String.fromCharCode(0, 1, 127, 128, 255)))]).toEqual([0, 1, 127, 128, 255])
})
