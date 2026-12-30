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

/** Where a key moves the highlight in a menu of `n` items, `at` being the highlighted one or -1. */
export function menuStep(key: string, at: number, n: number): number | undefined {
  if (key === 'ArrowDown') return (at + 1) % n
  if (key === 'ArrowUp') return at <= 0 ? n - 1 : at - 1
  if (key === 'Home') return 0
  if (key === 'End') return n - 1
  return undefined
}

/** The one right-click menu that may be open. It holds the keyboard while it is, and then gives it back. */
export class ContextMenu {
  private el: HTMLElement | undefined
  private back: HTMLElement | null = null
  constructor(private readonly doc: Document) {}

  get isOpen(): boolean {
    return this.el !== undefined
  }

  contains(node: Node | null): boolean {
    return this.el?.contains(node) ?? false
  }

  close(): void {
    const el = this.el
    if (!el) return
    const held = el.contains(this.doc.activeElement)
    this.el = undefined
    el.remove()
    if (held) this.back?.focus()
  }

  open(x: number, y: number, items: MenuItem[]): void {
    this.close()
    const el = h(this.doc, 'div', 'menu', '', { role: 'menu', tabindex: '-1' })
    for (const item of items) {
      const b = h(this.doc, 'button', '', item.label, { type: 'button', role: 'menuitem' })
      b.addEventListener('click', () => {
        this.close()
        item.run()
      })
      // The pointer takes the highlight from the keys, so only one item is ever marked.
      b.addEventListener('pointerenter', () => el.focus())
      el.append(b)
    }
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Tab') {
        e.preventDefault()
        return this.close()
      }
      const buttons = [...el.querySelectorAll('button')]
      const to = menuStep(e.key, buttons.indexOf(this.doc.activeElement as HTMLButtonElement), buttons.length)
      if (to === undefined) return
      e.preventDefault()
      e.stopPropagation()
      buttons[to].focus()
    })
    this.back = this.doc.activeElement as HTMLElement | null
    this.doc.body.append(el)
    // Kept inside the window.
    el.style.left = `${Math.max(EDGE_PX, Math.min(x, window.innerWidth - el.offsetWidth - EDGE_PX))}px`
    el.style.top = `${Math.max(EDGE_PX, Math.min(y, window.innerHeight - el.offsetHeight - EDGE_PX))}px`
    this.el = el
    // The menu itself, not an item: nothing is marked until a key or the pointer picks one.
    el.focus({ preventScroll: true })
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
