// The strips between panes that set how the room is shared.
import { drag } from './drag'
import { el as h } from './el'
import { ratioAt, type Divider } from './tree'

export function place(el: HTMLElement, box: { x: number; y: number; w: number; h: number }): void {
  el.style.left = `${box.x * 100}%`
  el.style.top = `${box.y * 100}%`
  el.style.width = `${box.w * 100}%`
  el.style.height = `${box.h * 100}%`
}

/** A divider is a thin strip along the edge between two panes. Only its position and length are set here: its
 * thickness (a few pixels, to be easy to grab) comes from the stylesheet, which a width of 0 would override. */
function placeDivider(el: HTMLElement, d: Divider): void {
  el.style.left = `${d.x * 100}%`
  el.style.top = `${d.y * 100}%`
  el.style.width = d.dir === 'right' ? '' : `${d.w * 100}%`
  el.style.height = d.dir === 'down' ? '' : `${d.h * 100}%`
}

export class Dividers {
  /** What each strip stands for now (its split and the box it divides), kept current as the layout changes. */
  private readonly drawn = new Map<string, { el: HTMLElement; d: Divider }>()

  constructor(
    private readonly stage: HTMLElement,
    private readonly dragged: (split: string, ratio: number) => void,
  ) {}

  /** Draws `want`. A divider that is still wanted keeps its element: the one being dragged holds the pointer, and a
   * new element would end the drag after its first step. */
  draw(want: Divider[]): void {
    const keep = new Set(want.map((d) => d.split))
    for (const [split, { el }] of this.drawn) {
      if (keep.has(split)) continue
      el.remove()
      this.drawn.delete(split)
    }
    for (const d of want) {
      const el = this.drawn.get(d.split)?.el ?? this.add(d.split)
      this.drawn.set(d.split, { el, d })
      el.className = `divider ${d.dir}`
      placeDivider(el, d)
    }
  }

  private add(split: string): HTMLElement {
    const el = h(this.stage.ownerDocument, 'div', '', '', { 'data-split': split })
    el.addEventListener('pointerdown', (down) => {
      const d = this.drawn.get(split)?.d
      if (!d) return
      const rect = this.stage.getBoundingClientRect()
      drag(el, down, (e) => this.dragged(split, ratioAt(d, { x: (e.clientX - rect.left) / rect.width, y: (e.clientY - rect.top) / rect.height })))
    })
    this.stage.append(el)
    return el
  }
}
