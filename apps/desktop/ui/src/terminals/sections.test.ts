import { describe, expect, test } from 'bun:test'
import {
  MAX_HEIGHT,
  MIN_HEIGHT,
  clampHeight,
  defaultState,
  dragTargets,
  layoutFor,
  load,
  parse,
  resetHeights,
  resizePair,
  save,
  setCollapsed,
  toggle,
} from './sections'

describe('sidebar sections', () => {
  test('clamps custom heights to sensible minimums and maximums', () => {
    expect(clampHeight('spaces', 10)).toBe(MIN_HEIGHT.spaces)
    expect(clampHeight('agents', 10)).toBe(MIN_HEIGHT.agents)
    expect(clampHeight('helpers', 10)).toBe(MIN_HEIGHT.helpers)
    expect(clampHeight('spaces', 9999)).toBe(MAX_HEIGHT)
    expect(clampHeight('spaces', 150.6)).toBe(151)
    expect(clampHeight('spaces', Number.NaN)).toBeNull()
  })

  test('toggles and expands sections without dropping custom heights', () => {
    const sized = resizePair(defaultState(), 'spaces', 'agents', 180, 220, 40)
    const folded = toggle(sized, 'spaces')
    expect(folded.collapsed.spaces).toBe(true)
    expect(folded.heights.spaces).toBe(220)
    const reopened = setCollapsed(folded, 'spaces', false)
    expect(reopened.collapsed.spaces).toBe(false)
    expect(reopened.heights.spaces).toBe(220)
  })

  test('resizing a pair preserves total height and respects both minimums', () => {
    const base = defaultState()
    const down = resizePair(base, 'spaces', 'agents', 160, 200, 50)
    expect(down.heights.spaces).toBe(210)
    expect(down.heights.agents).toBe(150)

    const clampedTop = resizePair(base, 'spaces', 'agents', 160, 200, -500)
    expect(clampedTop.heights.spaces).toBe(MIN_HEIGHT.spaces)
    expect(clampedTop.heights.agents).toBe(360 - MIN_HEIGHT.spaces)

    const clampedBottom = resizePair(base, 'spaces', 'agents', 160, 200, 500)
    expect(clampedBottom.heights.agents).toBe(MIN_HEIGHT.agents)
    expect(clampedBottom.heights.spaces).toBe(360 - MIN_HEIGHT.agents)

    // When combined height is smaller than both minimums, do not corrupt state.
    const tiny = resizePair(base, 'spaces', 'agents', 40, 40, 20)
    expect(tiny).toEqual(base)
  })

  test('double-click reset clears custom heights while keeping collapsed flags', () => {
    const state = toggle(resizePair(defaultState(), 'spaces', 'agents', 160, 200, 40), 'helpers')
    const reset = resetHeights(state)
    expect(reset.heights).toEqual({ spaces: null, agents: null, helpers: null })
    expect(reset.collapsed.helpers).toBe(true)
  })

  test('picks drag targets across collapsed sections and hides helpers boundary when helpers are hidden', () => {
    const base = defaultState()
    expect(dragTargets(base, 'spaces-agents', { helpers: false })).toEqual(['spaces', 'agents'])
    expect(dragTargets(base, 'agents-helpers', { helpers: false })).toBeNull()
    expect(dragTargets(base, 'agents-helpers', { helpers: true })).toEqual(['agents', 'helpers'])

    const agentsFolded = setCollapsed(base, 'agents', true)
    expect(dragTargets(agentsFolded, 'spaces-agents', { helpers: true })).toEqual(['spaces', 'helpers'])
    expect(dragTargets(agentsFolded, 'spaces-agents', { helpers: false })).toBeNull()
    expect(dragTargets(agentsFolded, 'agents-helpers', { helpers: true })).toEqual(['spaces', 'helpers'])
  })

  test('collapsed sections give space to expanded ones, and rail mode ignores collapse and heights', () => {
    const state = setCollapsed(resizePair(defaultState(), 'spaces', 'agents', 180, 220, 20), 'agents', true)
    const open = layoutFor(state, { helpers: false }, false)
    expect(open.agents).toEqual({ collapsed: true, flex: '0 0 auto', maxHeight: 'none' })
    expect(open.spaces).toEqual({ collapsed: false, flex: '1 1 auto', maxHeight: 'none' })

    const rail = layoutFor(state, { helpers: true }, true)
    expect(rail.spaces).toEqual({ collapsed: false, flex: '', maxHeight: '' })
    expect(rail.agents).toEqual({ collapsed: false, flex: '', maxHeight: '' })
    expect(rail.helpers).toEqual({ collapsed: false, flex: '', maxHeight: '' })
  })

  test('persists to storage and safely parses malformed input', () => {
    const mem = new Map<string, string>()
    const store = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) }
    expect(load(store)).toEqual(defaultState())

    const saved = toggle(resizePair(defaultState(), 'spaces', 'agents', 160, 200, 30), 'helpers')
    save(store, saved)
    expect(load(store)).toEqual(saved)

    expect(parse('not json')).toEqual(defaultState())
    expect(parse('{"collapsed":{"spaces":"yes"},"heights":{"spaces":10,"agents":"tall","helpers":99999}}')).toEqual({
      collapsed: { spaces: false, agents: false, helpers: false },
      heights: { spaces: MIN_HEIGHT.spaces, agents: null, helpers: MAX_HEIGHT },
    })
    expect(
      load({
        getItem: () => {
          throw new Error('storage disabled')
        },
      }),
    ).toEqual(defaultState())
  })
})
