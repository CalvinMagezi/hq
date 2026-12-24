import { describe, expect, test } from 'bun:test'
import { addAction, Gestures, keyAction, type Gesture, type Point } from './screenGestures'

const box = { left: 100, top: 0, width: 200, height: 100 }
const p = (x: number, y: number, time: number, more: Partial<Point> = {}): Point => ({ id: 1, x, y, time, ...more })
const acts = (gs: Gesture[]) => gs.map((g) => (g.kind === 'act' ? g.action : g))

function tap(g: Gestures, x: number, y: number, time: number) {
  g.down(p(x, y, time))
  return acts(g.up(p(x, y, time + 80), box))
}

describe('screen gestures', () => {
  test('a tap clicks that fraction of the picture, and a second one is the second click', () => {
    const g = new Gestures()
    expect(tap(g, 200, 50, 0)).toEqual([{ type: 'click', x: 0.5, y: 0.5, button: 'left' }])
    expect(tap(g, 206, 52, 200)).toEqual([{ type: 'click', x: 0.53, y: 0.52, button: 'left', first: 2 }])
    expect(tap(g, 200, 50, 2000)).toEqual([{ type: 'click', x: 0.5, y: 0.5, button: 'left' }])
  })

  test('a hold is a right click', () => {
    const g = new Gestures()
    g.down(p(150, 25, 0))
    expect(g.resting()).toBe(true)
    expect(acts(g.up(p(150, 25, 600), box))).toEqual([{ type: 'click', x: 0.25, y: 0.25, button: 'right' }])
  })

  test('a hold and move drags, and a swipe scrolls', () => {
    const g = new Gestures()
    g.down(p(100, 0, 0))
    expect(g.move(p(200, 50, 600), box)).toEqual([])
    expect(acts(g.up(p(300, 100, 700), box))).toEqual([{ type: 'drag', x: 0, y: 0, to_x: 1, to_y: 1, button: 'left' }])

    g.down(p(200, 90, 1000))
    expect(acts(g.move(p(200, 40, 1100), box))).toEqual([{ type: 'scroll', x: 0.5, y: 0.9, dx: 0, dy: 2 }])
    expect(acts(g.move(p(200, 16, 1150), box))).toEqual([{ type: 'scroll', x: 0.5, y: 0.9, dx: 0, dy: 1 }])
    expect(g.up(p(200, 16, 1200), box)).toEqual([])
  })

  test('two fingers move the view and never click the computer', () => {
    const g = new Gestures()
    g.down(p(100, 50, 0))
    g.down(p(200, 50, 10, { id: 2 }))
    const zoomed = g.move(p(300, 50, 20, { id: 2 }), box)
    expect(zoomed).toEqual([{ kind: 'view', scale: 2, x: 200, y: 50, dx: 50, dy: 0 }])
    expect(g.up(p(300, 50, 30, { id: 2 }), box)).toEqual([])
    expect(g.move(p(100, 90, 40), box)).toEqual([])
    expect(g.up(p(100, 90, 50), box)).toEqual([])
  })

  test('a mouse drags at once and its right button right clicks', () => {
    const g = new Gestures()
    g.down(p(100, 0, 0, { mouse: true, button: 0 }))
    g.move(p(150, 0, 5, { mouse: true }), box)
    expect(acts(g.up(p(150, 0, 9, { mouse: true }), box))).toEqual([{ type: 'drag', x: 0, y: 0, to_x: 0.25, to_y: 0, button: 'left' }])
    g.down(p(100, 0, 20, { mouse: true, button: 2 }))
    expect(acts(g.up(p(100, 0, 30, { mouse: true }), box))).toEqual([{ type: 'click', x: 0, y: 0, button: 'right' }])
  })

  test('scrolls and typed letters that wait are joined', () => {
    const scroll = { type: 'scroll', x: 0.5, y: 0.5, dx: 0, dy: 1 } as const
    expect(addAction(addAction([], scroll), scroll)).toEqual([{ ...scroll, dy: 2 }])
    expect(addAction([{ type: 'type', text: 'h' }], { type: 'type', text: 'q' })).toEqual([{ type: 'type', text: 'hq' }])
  })

  test('a real keyboard types characters and presses shortcuts', () => {
    const none = { metaKey: false, ctrlKey: false, altKey: false, shiftKey: false }
    expect(keyAction({ ...none, key: 'A', shiftKey: true })).toEqual({ type: 'type', text: 'A' })
    expect(keyAction({ ...none, key: 'v', metaKey: true })).toEqual({ type: 'key', key: 'v', mods: ['cmd'] })
    expect(keyAction({ ...none, key: 'Enter' })).toEqual({ type: 'key', key: 'return', mods: [] })
    expect(keyAction({ ...none, key: 'Shift', shiftKey: true })).toBeNull()
  })
})
