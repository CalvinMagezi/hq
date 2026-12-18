import { describe, expect, test } from 'bun:test'
import { mergePartner, sidesWithNeighbour, tabStep } from './arrange'
import type { Node, Space, Tab } from './types'

const pane = (id: string): Node => ({ kind: 'pane', id, folder: '/w' }) as Node
// a on the left; b over c on the right.
const three: Node = {
  kind: 'split',
  id: 'x1',
  dir: 'right',
  ratio: 0.5,
  a: pane('a'),
  b: { kind: 'split', id: 'x2', dir: 'down', ratio: 0.7, a: pane('b'), b: pane('c') },
}

describe('sidesWithNeighbour', () => {
  test('a pane can move only towards another pane', () => {
    expect(sidesWithNeighbour(three, 'a')).toEqual(['right'])
    expect(sidesWithNeighbour(three, 'b')).toEqual(['left', 'down'])
    expect(sidesWithNeighbour(three, 'c')).toEqual(['left', 'up'])
  })
  test('a lone pane, or one that is not there, has nowhere to go', () => {
    expect(sidesWithNeighbour(pane('a'), 'a')).toEqual([])
    expect(sidesWithNeighbour(three, 'zzz')).toEqual([])
  })
})

const tab = (id: string): Tab => ({ id, root: pane(`p${id}`), focus: `p${id}` }) as Tab
const space = { id: 's1', folder: '/w', active_tab: 'b1', tabs: [tab('b1'), tab('b2'), tab('b3')] } as Space

describe('tabStep', () => {
  test('moves one place, and stops at the ends', () => {
    expect(tabStep(space, 'b2', true)).toBe(2)
    expect(tabStep(space, 'b2', false)).toBe(0)
    expect(tabStep(space, 'b1', false)).toBeUndefined()
    expect(tabStep(space, 'b3', true)).toBeUndefined()
    expect(tabStep(space, 'nope', true)).toBeUndefined()
  })
})

describe('mergePartner', () => {
  test('the one before, or the one after for the first', () => {
    expect(mergePartner(space, 'b3')?.id).toBe('b2')
    expect(mergePartner(space, 'b1')?.id).toBe('b2')
  })
  test('nothing to combine with when it is alone', () => {
    expect(mergePartner({ ...space, tabs: [tab('b1')] }, 'b1')).toBeUndefined()
  })
})
