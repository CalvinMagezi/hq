// What a menu key or a right-click entry does to the layout, as the edit it asks the host for. No page here, so it
// can be tested alone.
import { t as say } from '../../../../hq-web/src/strings'
import { mergePartner, sidesWithNeighbour, tabStep, type Side } from './arrange'
import type { MenuItem } from './menu'
import { activeSpace, activeTab, around, panesOf, tabForNumber } from './tree'
import type { Action, Space, Tab, View } from './types'

/** The most terminals a tab's menu offers to combine with. */
const COMBINE_WITH = 8

/** The edit `command` makes on the terminal in front, or undefined when it has nothing to do (or is not an edit). */
export function layoutCommand(command: string, layout: View['layout']): Action | undefined {
  const space = activeSpace(layout)
  const tab = activeTab(space)
  if (!space || !tab) return undefined
  const pane = tab.focus
  const [name, arg = ''] = command.split(':')
  switch (name) {
    case 'new_tab':
      return { type: 'new_tab', space: space.id, pane }
    case 'split_right':
      return { type: 'split', pane, dir: 'right' }
    case 'split_down':
      return { type: 'split', pane, dir: 'down' }
    case 'move_pane':
      return { type: 'move_pane', pane, side: arg as Side }
    case 'break_pane':
      return panesOf(tab.root).length > 1 ? { type: 'break_pane', pane } : undefined
    case 'move_tab_left':
    case 'move_tab_right': {
      const to = tabStep(space, tab.id, name === 'move_tab_right')
      return to === undefined ? undefined : { type: 'move_tab', tab: tab.id, to }
    }
    case 'merge_tab': {
      const partner = mergePartner(space, tab.id)
      return partner && { type: 'merge_tab', tab: tab.id, into: partner.id, dir: 'right' }
    }
    case 'tab': {
      const target = tabForNumber(space, Number(arg))
      return target && { type: 'show_tab', tab: target.id }
    }
    case 'next_tab':
    case 'prev_tab': {
      const target = around(space.tabs, tab.id, name === 'next_tab')
      return target && { type: 'show_tab', tab: target.id }
    }
    case 'next_space':
    case 'prev_space': {
      const target = around(layout.spaces, space.id, name === 'next_space')
      return target && { type: 'show_space', space: target.id }
    }
    default:
      return undefined
  }
}

/** The pane after or before the one in front, in its terminal. */
export function nextPane(tab: Tab, forward: boolean): string | undefined {
  return around(panesOf(tab.root).map((id) => ({ id })), tab.focus, forward)?.id
}

/** The entries of a terminal's right-click menu that move it along the strip or combine it with another one. */
export function tabArrangeItems(space: Space, tab: string, labels: string[], act: (a: Action) => void): MenuItem[] {
  const items: MenuItem[] = []
  const left = tabStep(space, tab, false)
  const right = tabStep(space, tab, true)
  if (left !== undefined) items.push({ label: say('term_move_left'), run: () => act({ type: 'move_tab', tab, to: left }) })
  if (right !== undefined) items.push({ label: say('term_move_right'), run: () => act({ type: 'move_tab', tab, to: right }) })
  // Combining puts every pane of this terminal into the other one; the shells keep running.
  space.tabs.forEach((other, at) => {
    if (other.id === tab || at >= COMBINE_WITH) return
    // Terminals with one name (three plain shells) are told apart by their place in the strip.
    const name = labels.indexOf(labels[at]) === labels.lastIndexOf(labels[at]) ? labels[at] : `${labels[at]} (${at + 1})`
    items.push({ label: say('term_combine_side', { name }), run: () => act({ type: 'merge_tab', tab, into: other.id, dir: 'right' }) })
    items.push({ label: say('term_combine_stacked', { name }), run: () => act({ type: 'merge_tab', tab, into: other.id, dir: 'down' }) })
  })
  return items
}

/** The arranging entries of a pane's right-click menu: split, move towards a neighbour, take out. */
export function paneArrangeItems(layout: View['layout'], pane: string, act: (a: Action) => void): MenuItem[] {
  const tab = layout.spaces.flatMap((s) => s.tabs).find((x) => panesOf(x.root).includes(pane))
  if (!tab) return []
  const items: MenuItem[] = [
    { label: say('term_split_right'), run: () => act({ type: 'split', pane, dir: 'right' }) },
    { label: say('term_split_down'), run: () => act({ type: 'split', pane, dir: 'down' }) },
  ]
  for (const side of sidesWithNeighbour(tab.root, pane)) {
    items.push({ label: say(`term_move_${side}`), run: () => act({ type: 'move_pane', pane, side }) })
  }
  if (panesOf(tab.root).length > 1) items.push({ label: say('term_move_own'), run: () => act({ type: 'break_pane', pane }) })
  return items
}
