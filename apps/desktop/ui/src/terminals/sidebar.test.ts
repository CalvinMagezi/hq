import { describe, expect, test } from 'bun:test'
import { DEFAULT, MAX, MIN, RAIL, SNAP, clamp, dragged, load, parse, save, shown, toggled } from './sidebar'

describe('the sidebar width', () => {
  test('a width stays between the limits, and junk is the usual width', () => {
    expect(clamp(10)).toBe(MIN)
    expect(clamp(9000)).toBe(MAX)
    expect(clamp(300.6)).toBe(301)
    expect(clamp(Number.NaN)).toBe(DEFAULT)
  })

  test('dragging narrower than the snap point folds it, and keeps the width it had', () => {
    const open = { width: 260, collapsed: false }
    expect(dragged(open, -50)).toEqual({ width: 210, collapsed: false })
    expect(dragged(open, -(260 - SNAP) - 1)).toEqual({ width: 260, collapsed: true })
    expect(dragged(open, 500).width).toBe(MAX)
    expect(dragged(open, -100).width).toBe(MIN)
  })

  test('dragging out from the rail opens it past the snap point, not before', () => {
    const rail = { width: 300, collapsed: true }
    expect(shown(rail)).toBe(RAIL)
    expect(dragged(rail, 20)).toEqual({ width: 300, collapsed: true })
    expect(dragged(rail, 200)).toEqual({ width: 252, collapsed: false })
  })

  test('toggling keeps the open width for the way back', () => {
    const folded = toggled({ width: 300, collapsed: false })
    expect(folded).toEqual({ width: 300, collapsed: true })
    expect(shown(toggled(folded))).toBe(300)
  })

  test('what was saved is read back, and anything else is the default', () => {
    const mem = new Map<string, string>()
    const store = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) }
    expect(load(store)).toEqual({ width: DEFAULT, collapsed: false })
    save(store, { width: 300, collapsed: true })
    expect(load(store)).toEqual({ width: 300, collapsed: true })
    expect(parse('{"width":"wide","collapsed":"yes"}')).toEqual({ width: DEFAULT, collapsed: false })
    expect(parse('{"width":9999}').width).toBe(MAX)
    expect(parse('nonsense')).toEqual({ width: DEFAULT, collapsed: false })
    expect(load({ getItem: () => { throw new Error('off') } })).toEqual({ width: DEFAULT, collapsed: false })
  })
})
