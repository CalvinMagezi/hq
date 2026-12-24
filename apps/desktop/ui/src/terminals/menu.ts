// The page's small click helpers: the right-click menu, and the close button that asks once more.
import { t as say } from '../../../../hq-web/src/strings'
import { el as h } from './el'
import { agentsText } from './format'

export interface MenuItem {
  label: string
  run: () => void
}

const EDGE_PX = 4
/** How long a close button waits for its second tap. */
const ARMED_MS = 3500

/** The one right-click menu that may be open. */
export class ContextMenu {
  private el: HTMLElement | undefined
  constructor(private readonly doc: Document) {}

  get isOpen(): boolean {
    return this.el !== undefined
  }

  contains(node: Node | null): boolean {
    return this.el?.contains(node) ?? false
  }

  close(): void {
    this.el?.remove()
    this.el = undefined
  }

  open(x: number, y: number, items: MenuItem[]): void {
    this.close()
    const el = h(this.doc, 'div', 'menu', '', { role: 'menu' })
    for (const item of items) {
      const b = h(this.doc, 'button', '', item.label, { type: 'button', role: 'menuitem' })
      b.addEventListener('click', () => {
        this.close()
        item.run()
      })
      el.append(b)
    }
    this.doc.body.append(el)
    // Kept inside the window.
    el.style.left = `${Math.max(EDGE_PX, Math.min(x, window.innerWidth - el.offsetWidth - EDGE_PX))}px`
    el.style.top = `${Math.max(EDGE_PX, Math.min(y, window.innerHeight - el.offsetHeight - EDGE_PX))}px`
    this.el = el
  }
}

/** A close button that ends `agents` agents asks once more: the first tap says so, the second closes.
 * With no agent in it, one tap closes. The ask lapses after a few seconds. */
export function guardedClose(btn: HTMLElement, agents: number, close: () => void): void {
  let lapse: ReturnType<typeof setTimeout> | undefined
  btn.addEventListener('click', (e) => {
    e.stopPropagation()
    if (agents === 0 || btn.classList.contains('armed')) {
      clearTimeout(lapse)
      return close()
    }
    const was = [...btn.childNodes]
    btn.classList.add('armed')
    btn.replaceChildren(say('term_end_agents_q', { agents: agentsText(agents) }))
    btn.title = say('term_click_again')
    lapse = setTimeout(() => {
      btn.classList.remove('armed')
      btn.replaceChildren(...was)
      btn.title = btn.getAttribute('aria-label') ?? ''
    }, ARMED_MS)
  })
}
