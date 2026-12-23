// "Jump to the newest output": a small button in the corner of a terminal that has been scrolled up,
// so reading back through a long session and getting back to the prompt are one click apart. It is
// shown only while the view is above the bottom of the buffer.
import { t as say } from '../../../../hq-web/src/strings'
import type { Terminal } from '@xterm/xterm'

/** Whether the view is above the newest row: the view starts higher than where the buffer's own live part starts. */
export function scrolledUp(viewportY: number, baseY: number): boolean {
  return viewportY < baseY
}

export function addJumpButton(doc: Document, host: HTMLElement, term: Terminal): void {
  const button = doc.createElement('button')
  button.type = 'button'
  button.className = 'jump'
  button.hidden = true
  button.textContent = say('term_jump')
  button.title = say('term_jump_newest')
  // Clicking it must not take the keyboard from the terminal.
  button.addEventListener('mousedown', (e) => {
    e.preventDefault()
    e.stopPropagation()
  })
  button.addEventListener('click', () => {
    term.scrollToBottom()
    term.focus()
  })
  host.append(button)
  const update = (): void => {
    const b = term.buffer.active
    button.hidden = !scrolledUp(b.viewportY, b.baseY)
  }
  term.onScroll(update)
  term.onWriteParsed(update)
}
