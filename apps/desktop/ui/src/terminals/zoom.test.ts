import { describe, expect, test } from 'bun:test'
import { clampStep, loadStep, saveStep, zoomKey } from './zoom'

const k = (key: string, mods: Record<string, boolean> = {}) => ({ type: 'keydown', key, metaKey: true, ctrlKey: false, altKey: false, ...mods })

describe('zoom', () => {
  test('keys', () => {
    expect(zoomKey(k('='))).toBe(1)
    expect(zoomKey(k('+'))).toBe(1)
    expect(zoomKey(k('-'))).toBe(-1)
    expect(zoomKey(k('0'))).toBe(0)
    expect(zoomKey(k('1'))).toBeNull()
    expect(zoomKey(k('=', { metaKey: false }))).toBeNull()
    expect(zoomKey(k('0', { altKey: true }))).toBeNull()
    expect(zoomKey({ ...k('='), type: 'keyup' })).toBeNull()
  })
  test('the step stays in range and is remembered', () => {
    expect(clampStep(99)).toBe(14)
    expect(clampStep(-99)).toBe(-4)
    const mem: Record<string, string> = {}
    const store = { getItem: (key: string) => mem[key] ?? null, setItem: (key: string, v: string) => void (mem[key] = v) }
    expect(loadStep(store)).toBe(0)
    saveStep(store, 3)
    expect(loadStep(store)).toBe(3)
    mem['hq.terminal.zoom'] = 'junk'
    expect(loadStep(store)).toBe(0)
  })
})
