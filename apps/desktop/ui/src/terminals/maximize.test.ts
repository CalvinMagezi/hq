import { describe, expect, test } from 'bun:test'
import { Maximized } from './maximize'
import type { Node, Tab } from './types'

const pane = (id: string): Node => ({ kind: 'pane', id }) as Node
const split = (a: Node, b: Node, ratio = 0.5): Node => ({ kind: 'split', id: 's', dir: 'right', ratio, a, b }) as Node
const tab = (root: Node, focus: string): Tab => ({ id: 't', root, focus }) as Tab

describe('Maximized', () => {
  const two = tab(split(pane('a'), pane('b')), 'a')

  test('the focused pane fills the stage, and a second press shows them all', () => {
    const m = new Maximized()
    m.toggle(two)
    expect(m.of(two)).toEqual({ panes: [{ id: 'a', x: 0, y: 0, w: 1, h: 1 }], dividers: [], hiding: 2 })
    m.toggle(two)
    expect(m.of(two).panes.map((p) => p.id)).toEqual(['a', 'b'])
    expect(m.of(two).hiding).toBe(0)
  })

  test('moving the focus shows the other one full size', () => {
    const m = new Maximized()
    m.toggle(two)
    expect(m.of({ ...two, focus: 'b' }).panes.map((p) => p.id)).toEqual(['b'])
  })

  test('a split, a move or a closed pane shows them all, and stays that way', () => {
    for (const root of [
      split(split(pane('a'), pane('c')), pane('b')),
      split(pane('b'), pane('a')),
      pane('a'),
    ]) {
      const m = new Maximized()
      m.toggle(two)
      expect(m.of(tab(root, 'a')).hiding).toBe(0)
      expect(m.of(two).hiding).toBe(0)
    }
  })

  test('a lone pane has nothing to hide', () => {
    const m = new Maximized()
    const one = tab(pane('a'), 'a')
    m.toggle(one)
    expect(m.of(one).hiding).toBe(0)
    expect(m.of(two).hiding).toBe(0)
  })
})
