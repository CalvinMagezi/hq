// One pane of a split terminal filling the whole stage, so long output can be read without undoing the split.
// It is the page's own view: the host's layout is not touched, and nothing is saved.
import { layoutOf, type Divider, type PaneBox } from './tree'
import type { Tab } from './types'

export interface Shown {
  panes: PaneBox[]
  dividers: Divider[]
  /** How many panes the terminal has when only one of them is shown, else 0. */
  hiding: number
}

export class Maximized {
  /** By terminal: the arrangement it was maximized in. */
  private readonly held = new Map<string, string>()

  toggle(tab: Tab): void {
    if (this.held.delete(tab.id)) return
    const { panes } = layoutOf(tab.root)
    if (panes.length > 1) this.held.set(tab.id, JSON.stringify(panes))
  }

  /** What to draw. A split, a move or a closed pane, from here or from HQ, shows them all again: the person
   * would not see what changed otherwise. Moving the focus keeps it, and the newly focused pane fills the stage. */
  of(tab: Tab): Shown {
    const all = layoutOf(tab.root)
    const held = this.held.get(tab.id)
    if (held !== undefined && held !== JSON.stringify(all.panes)) this.held.delete(tab.id)
    if (!this.held.has(tab.id)) return { ...all, hiding: 0 }
    return { panes: [{ id: tab.focus, x: 0, y: 0, w: 1, h: 1 }], dividers: [], hiding: all.panes.length }
  }
}
