import { describe, expect, test } from 'bun:test'
import { forComputer, heldKeys, MAX_TYPED, shortcuts, typedClipboard, Wheel } from './screenDesk'
import { addAction, Gestures, keyAction } from './screenGestures'

const none = { metaKey: false, ctrlKey: false, altKey: false, shiftKey: false }

describe('the wheel', () => {
  test('saves small moves up until they are a line, both ways', () => {
    const wheel = new Wheel()
    expect(wheel.add({ deltaX: 0, deltaY: 25, deltaMode: 0 })).toBeNull()
    expect(wheel.add({ deltaX: 0, deltaY: 25, deltaMode: 0 })).toEqual({ dx: 0, dy: 1 })
    expect(wheel.add({ deltaX: -90, deltaY: 0, deltaMode: 0 })).toEqual({ dx: -2, dy: 0 })
  })

  test('a browser that counts in lines is not made to wait for forty of them', () => {
    expect(new Wheel().add({ deltaX: 0, deltaY: 3, deltaMode: 1 })).toEqual({ dx: 0, dy: 3 })
  })
})

describe('a mouse', () => {
  const box = { left: 0, top: 0, width: 100, height: 100 }
  const press = (mods: ReturnType<typeof heldKeys>) => {
    const g = new Gestures()
    const point = { id: 1, x: 50, y: 50, time: 0, mouse: true, button: 0, mods }
    g.down(point)
    return g.up(point, box)
  }

  test('a click carries the keys held with it, and none when none are', () => {
    expect(press(heldKeys({ ...none, shiftKey: true }))).toEqual([{ kind: 'act', action: { type: 'click', x: 0.5, y: 0.5, button: 'left', mods: ['shift'] } }])
    expect(press(heldKeys(none))).toEqual([{ kind: 'act', action: { type: 'click', x: 0.5, y: 0.5, button: 'left' } }])
  })

  test('only the last place the pointer rested waits to be sent', () => {
    expect(addAction([{ type: 'move', x: 0.1, y: 0.1 }], { type: 'move', x: 0.2, y: 0.2 })).toEqual([{ type: 'move', x: 0.2, y: 0.2 }])
  })
})

describe('a real keyboard', () => {
  test('Cmd Space presses the space bar', () => {
    expect(keyAction({ ...none, key: ' ', metaKey: true })).toEqual({ type: 'key', key: 'space', mods: ['cmd'] })
    expect(keyAction({ ...none, key: ' ' })).toEqual({ type: 'type', text: ' ' })
  })

  test('Cmd on a Mac means Ctrl to another system and stays Cmd to another Mac', () => {
    const copy = { type: 'key', key: 'c', mods: ['cmd'] } as const
    const sent = { type: 'key', key: 'c', mods: ['cmd' as const] }
    expect(forComputer(sent, true, false)).toEqual({ ...copy, mods: ['ctrl'] })
    expect(forComputer(sent, true, true)).toEqual(sent)
    expect(forComputer(sent, false, false)).toEqual(sent)
  })

  test('the keys a browser keeps have buttons, by system, and a phone has none', () => {
    expect(shortcuts('macos').map((s) => s.id)).toEqual(['switch_app', 'spotlight', 'close', 'quit'])
    expect(shortcuts('linux-x11').map((s) => s.id)).toEqual(['switch_window', 'close'])
    expect(shortcuts('android')).toEqual([])
  })

  test('the clipboard is typed whole or not at all', () => {
    expect(typedClipboard('one\r\ntwo\u0000')).toEqual({ text: 'one\ntwo' })
    expect(typedClipboard('')).toEqual({ problem: 'empty' })
    expect(typedClipboard('a'.repeat(MAX_TYPED))).toEqual({ text: 'a'.repeat(MAX_TYPED) })
    expect(typedClipboard('a'.repeat(MAX_TYPED + 1))).toEqual({ problem: 'long' })
  })
})
