import { describe, expect, test } from 'bun:test'
import { activeSpace, activeTab, around, layoutOf, panesOf, ratioAt, tabForNumber } from './tree'
import type { Node, Space } from './types'

const pane = (id: string): Node => ({ kind: 'pane', id, folder: '/w' })
const split = (id: string, dir: 'right' | 'down', ratio: number, a: Node, b: Node): Node => ({ kind: 'split', id, dir, ratio, a, b })

describe('where panes go', () => {
  test('one pane fills the stage', () => {
    const { panes, dividers } = layoutOf(pane('t1'))
    expect(panes).toEqual([{ id: 't1', x: 0, y: 0, w: 1, h: 1 }])
    expect(dividers).toEqual([])
  })

  test('a split to the right gives the first pane the left share and puts a divider between', () => {
    const { panes, dividers } = layoutOf(split('x1', 'right', 0.25, pane('t1'), pane('t2')))
    expect(panes).toEqual([
      { id: 't1', x: 0, y: 0, w: 0.25, h: 1 },
      { id: 't2', x: 0.25, y: 0, w: 0.75, h: 1 },
    ])
    expect(dividers).toHaveLength(1)
    expect(dividers[0]).toMatchObject({ split: 'x1', dir: 'right', x: 0.25, y: 0, h: 1 })
  })

  test('a nested split divides only its own half', () => {
    const tree = split('x1', 'right', 0.5, pane('t1'), split('x2', 'down', 0.5, pane('t2'), pane('t3')))
    const { panes } = layoutOf(tree)
    expect(panes.map((p) => p.id)).toEqual(['t1', 't2', 't3'])
    expect(panes[1]).toEqual({ id: 't2', x: 0.5, y: 0, w: 0.5, h: 0.5 })
    expect(panes[2]).toEqual({ id: 't3', x: 0.5, y: 0.5, w: 0.5, h: 0.5 })
    expect(panesOf(tree)).toEqual(['t1', 't2', 't3'])
  })

  test('dragging a divider gives a ratio inside its own box and never the edges', () => {
    const tree = split('x1', 'right', 0.5, pane('t1'), split('x2', 'down', 0.5, pane('t2'), pane('t3')))
    const { dividers } = layoutOf(tree)
    const inner = dividers.find((d) => d.split === 'x2')!
    expect(ratioAt(inner, { x: 0.9, y: 0.75 })).toBeCloseTo(0.75)
    expect(ratioAt(inner, { x: 0.9, y: 5 })).toBe(0.9)
    expect(ratioAt(inner, { x: 0.9, y: -5 })).toBe(0.1)
    const outer = dividers.find((d) => d.split === 'x1')!
    expect(ratioAt(outer, { x: 0.3, y: 0.5 })).toBeCloseTo(0.3)
  })
})

describe('what is shown', () => {
  const tab = (id: string) => ({ id, root: pane(`p${id}`), focus: `p${id}` })
  const space: Space = { id: 's1', folder: '/w', tabs: [tab('b1'), tab('b2'), tab('b3')], active_tab: 'b2' }

  test('the active space and tab fall back to the first when the saved ones are gone', () => {
    expect(activeSpace({ spaces: [space], active: 's1' })).toBe(space)
    expect(activeSpace({ spaces: [space], active: 'nope' })).toBe(space)
    expect(activeSpace({ spaces: [] })).toBeUndefined()
    expect(activeTab(space)?.id).toBe('b2')
    expect(activeTab({ ...space, active_tab: 'gone' })?.id).toBe('b1')
    expect(activeTab(undefined)).toBeUndefined()
  })

  test('Cmd+n picks the n-th tab and Cmd+9 the last', () => {
    expect(tabForNumber(space, 1)?.id).toBe('b1')
    expect(tabForNumber(space, 3)?.id).toBe('b3')
    expect(tabForNumber(space, 4)).toBeUndefined()
    expect(tabForNumber(space, 9)?.id).toBe('b3')
  })

  test('next and previous wrap round', () => {
    const items = [{ id: 'a' }, { id: 'b' }, { id: 'c' }]
    expect(around(items, 'c', true)?.id).toBe('a')
    expect(around(items, 'a', false)?.id).toBe('c')
    expect(around(items, 'zzz', true)).toBeUndefined()
    expect(around([], 'a', true)).toBeUndefined()
  })
})
