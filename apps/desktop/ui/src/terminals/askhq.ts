// "Ask HQ" beside a desk: the text a pane shows, and the small panel that sends it with a question.
// HQ answers in the panel; nothing is typed into the desk. The answer is HQ's text and is only ever
// put on the page as text, never as markup.
import { t as say } from '../../../../hq-web/src/strings'
import type { Backend } from './api'

/** How many lines above the visible rows are sent along. */
export const SCROLLBACK_LINES = 200
/** The most screen text sent; HQ's server trims from the start at the same size. */
export const MAX_SCREEN_CHARS = 16000
export const MAX_QUESTION_CHARS = 2000

/** The part of xterm's buffer this reads, so it can be tested without a terminal. */
export interface BufferLike {
  length: number
  baseY: number
  getLine(y: number): { isWrapped: boolean; translateToString(trimRight?: boolean): string } | undefined
}

/** The visible rows plus up to `SCROLLBACK_LINES` above them, wrapped lines joined, trailing blanks dropped, and the
 * newest `MAX_SCREEN_CHARS` kept. */
export function screenText(buffer: BufferLike, scrollback = SCROLLBACK_LINES): string {
  const lines: string[] = []
  for (let y = Math.max(0, buffer.baseY - scrollback); y < buffer.length; y++) {
    const line = buffer.getLine(y)
    if (!line) continue
    const text = line.translateToString(true)
    if (line.isWrapped && lines.length > 0) lines[lines.length - 1] += text
    else lines.push(text)
  }
  while (lines.length > 0 && lines[lines.length - 1] === '') lines.pop()
  const all = lines.join('\n')
  return all.length > MAX_SCREEN_CHARS ? all.slice(all.length - MAX_SCREEN_CHARS) : all
}

export type AskState = { kind: 'idle' } | { kind: 'thinking' } | { kind: 'answered'; answer: string } | { kind: 'error'; message: string }

/** The panel's state. A question asked while another is out is ignored, and an answer that arrives after the panel
 * moved on to a newer question is dropped. */
export class AskModel {
  state: AskState = { kind: 'idle' }
  private turn = 0

  constructor(
    private readonly backend: Pick<Backend, 'hubAsk'>,
    private readonly changed: (state: AskState) => void,
    private readonly plain: (e: unknown) => string = String,
  ) {}

  async ask(question: string, screen: string, label: string): Promise<void> {
    const q = question.trim()
    if (q === '' || this.state.kind === 'thinking') return
    const mine = ++this.turn
    this.set({ kind: 'thinking' })
    try {
      const answer = await this.backend.hubAsk(q.slice(0, MAX_QUESTION_CHARS), screen, label)
      if (mine === this.turn) this.set({ kind: 'answered', answer })
    } catch (e) {
      if (mine === this.turn) this.set({ kind: 'error', message: this.plain(e) })
    }
  }

  /** Back to nothing asked. An answer still on its way is for the desk left behind, and is dropped. */
  reset(): void {
    this.turn += 1
    this.set({ kind: 'idle' })
  }

  private set(state: AskState): void {
    this.state = state
    this.changed(state)
  }
}

export interface AskPanel {
  /** Opens the panel for a desk (`id`, called `label`) and puts the cursor in the question box. The answer about
   * another desk goes; the same desk keeps its own. */
  open(id: string, label: string, screen: () => string): void
  close(): void
  readonly el: HTMLElement
}

/** `onClose` gives the keyboard back to the terminal. */
export function createAskPanel(doc: Document, backend: Pick<Backend, 'hubAsk'>, onClose: () => void, plain?: (e: unknown) => string): AskPanel {
  const el = doc.createElement('aside')
  el.id = 'ask-panel'
  el.hidden = true
  const title = doc.createElement('div')
  title.className = 'ask-title'
  const name = doc.createElement('span')
  const close = doc.createElement('button')
  close.type = 'button'
  close.className = 'ask-close'
  close.textContent = '×'
  close.setAttribute('aria-label', say('term_ask_close'))
  const box = doc.createElement('textarea')
  box.className = 'ask-box'
  box.rows = 3
  box.maxLength = MAX_QUESTION_CHARS
  box.placeholder = say('term_ask_placeholder')
  const out = doc.createElement('div')
  out.className = 'ask-out'
  out.setAttribute('aria-live', 'polite')
  el.append(title, box, out)
  title.append(name, close)

  let about: string | undefined
  let label = ''
  let screen: () => string = () => ''
  const model = new AskModel(
    backend,
    (s) => {
      out.className = `ask-out ${s.kind}`
      out.textContent = s.kind === 'thinking' ? say('term_thinking') : s.kind === 'answered' ? s.answer : s.kind === 'error' ? s.message : ''
    },
    plain,
  )
  box.addEventListener('keydown', (e) => {
    e.stopPropagation()
    if (e.key === 'Escape') panel.close()
    else if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault()
      void model.ask(box.value, screen(), label)
    }
  })
  close.addEventListener('click', () => panel.close())
  const panel: AskPanel = {
    el,
    open(id, next, read) {
      if (id !== about) model.reset()
      about = id
      label = next
      screen = read
      name.textContent = say('term_ask_titled', { name: next })
      el.hidden = false
      box.focus()
    },
    close() {
      if (el.hidden) return
      el.hidden = true
      // Hidden is not blurred: without this the box keeps the keyboard in WebKit.
      box.blur()
      onClose()
    },
  }
  return panel
}
