import { describe, expect, test } from 'bun:test'
import { layoutCommand, nextPane, paneArrangeItems, tabArrangeItems } from './commands'
import type { Action, Node, Space, Tab, View } from './types'

const pane = (id: string): Node => ({ kind: 'pane', id, folder: '/w' }) as Node
const pair: Node = { kind: 'split', id: 'x1', dir: 'right', ratio: 0.5, a: pane('a'), b: pane('b') }
const tab = (id: string, root: Node, focus: string): Tab => ({ id, root, focus }) as Tab
const layoutOn = (active_tab: string): View['layout'] =>
  ({
    active: 's1',
    spaces: [
      { id: 's1', folder: '/w', active_tab, tabs: [tab('t1', pair, 'a'), tab('t2', pane('c'), 'c')] },
      { id: 's2', folder: '/x', active_tab: 't3', tabs: [tab('t3', pane('d'), 'd')] },
    ],
  }) as View['layout']

describe('layoutCommand', () => {
  const cases: Array<[string, Action | undefined]> = [
    ['new_tab', { type: 'new_tab', space: 's1', pane: 'a' }],
    ['split_right', { type: 'split', pane: 'a', dir: 'right' }],
    ['split_down', { type: 'split', pane: 'a', dir: 'down' }],
    ['move_pane:right', { type: 'move_pane', pane: 'a', side: 'right' }],
    ['break_pane', { type: 'break_pane', pane: 'a' }],
    ['move_tab_left', undefined],
    ['move_tab_right', { type: 'move_tab', tab: 't1', to: 1 }],
    ['tab:2', { type: 'show_tab', tab: 't2' }],
    ['tab:7', undefined],
    ['next_tab', { type: 'show_tab', tab: 't2' }],
    ['prev_tab', { type: 'show_tab', tab: 't2' }],
    ['next_space', { type: 'show_space', space: 's2' }],
    ['zoom_in', undefined],
    ['close_pane', undefined],
  ]
  for (const [command, want] of cases) test(command, () => expect(layoutCommand(command, layoutOn('t1'))).toEqual(want as Action))

  test('a lone pane is not taken out of its own terminal', () => expect(layoutCommand('break_pane', layoutOn('t2'))).toBeUndefined())
  test('nothing open, nothing to do', () => expect(layoutCommand('new_tab', { spaces: [] } as unknown as View['layout'])).toBeUndefined())
  test('a terminal is combined with the one beside it', () => {
    expect(layoutCommand('merge_tab', layoutOn('t1'))).toEqual({ type: 'merge_tab', tab: 't1', into: 't2', dir: 'right' })
  })
})

test('nextPane goes round', () => {
  const t = tab('t1', pair, 'b')
  expect(nextPane(t, true)).toBe('a')
  expect(nextPane(t, false)).toBe('a')
})

describe('the arranging menus', () => {
  test('a terminal moves where there is room and combines with the others', () => {
    const did: Action[] = []
    const items = tabArrangeItems(layoutOn('t1').spaces[0] as Space, 't1', ['one', 'two'], (a) => did.push(a))
    expect(items).toHaveLength(3)
    items.forEach((i) => i.run())
    expect(did.map((a) => a.type)).toEqual(['move_tab', 'merge_tab', 'merge_tab'])
    expect(items[1].label).toContain('two')
  })
  test('a pane can be split, moved to its neighbour and taken out; a lone one only split', () => {
    const did: Action[] = []
    paneArrangeItems(layoutOn('t1'), 'a', (a) => did.push(a)).forEach((i) => i.run())
    expect(did.map((a) => a.type)).toEqual(['split', 'split', 'move_pane', 'break_pane'])
    expect(paneArrangeItems(layoutOn('t1'), 'c', () => undefined)).toHaveLength(2)
    expect(paneArrangeItems(layoutOn('t1'), 'gone', () => undefined)).toEqual([])
  })
})
