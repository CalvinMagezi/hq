// Find in a terminal's scrollback: Cmd F opens a small bar in the top right of the pane, typing marks
// every match and jumps to the nearest, Enter and Shift Enter (or Cmd G and Shift Cmd G) step through
// them, Escape closes it and gives the keyboard back to the terminal. xterm.js does the searching.
import { t as say } from '../../../../hq-web/src/strings'
import { SearchAddon } from '@xterm/addon-search'
import type { Terminal } from '@xterm/xterm'

const DECORATIONS = {
  matchBackground: '#1f4a63',
  matchOverviewRuler: '#00adee',
  activeMatchBackground: '#ffb300',
  activeMatchColorOverviewRuler: '#ffb300',
}

/** The words under the box once a search has run. */
export function resultText(count: number, index: number, typed: boolean): string {
  if (!typed) return ''
  if (count === 0) return say('term_no_results')
  return index < 0 ? `${count}+` : say('term_x_of_y', { done: index + 1, total: count })
}

export class FindBar {
  readonly addon = new SearchAddon()
  private readonly bar: HTMLDivElement
  private readonly input: HTMLInputElement
  private readonly count: HTMLSpanElement

  constructor(
    doc: Document,
    host: HTMLElement,
    private readonly term: Terminal,
  ) {
    this.bar = doc.createElement('div')
    this.bar.className = 'find'
    this.bar.hidden = true
    this.input = doc.createElement('input')
    this.input.type = 'text'
    this.input.spellcheck = false
    this.input.autocomplete = 'off'
    this.input.placeholder = say('term_find')
    this.input.setAttribute('aria-label', say('term_find_here'))
    this.count = doc.createElement('span')
    this.count.className = 'find-count'
    const button = (label: string, title: string, run: () => void): HTMLButtonElement => {
      const b = doc.createElement('button')
      b.type = 'button'
      b.textContent = label
      b.title = title
      b.setAttribute('aria-label', title)
      b.addEventListener('mousedown', (e) => e.preventDefault())
      b.addEventListener('click', run)
      return b
    }
    this.bar.append(
      this.input,
      this.count,
      button('↑', say('term_find_prev'), () => this.step(false)),
      button('↓', say('term_find_next'), () => this.step(true)),
      button('×', say('term_close_escape'), () => this.close()),
    )
    host.append(this.bar)
    this.addon.onDidChangeResults(({ resultIndex, resultCount }) => {
      this.count.textContent = resultText(resultCount, resultIndex, this.input.value !== '')
    })
    this.input.addEventListener('input', () => this.search(true))
    this.input.addEventListener('keydown', (e) => {
      // Nothing typed here reaches the terminal or the app's own keys.
      e.stopPropagation()
      if (e.key === 'Escape') {
        e.preventDefault()
        this.close()
      } else if (e.key === 'Enter') {
        e.preventDefault()
        this.step(!e.shiftKey)
      } else if (e.metaKey && e.key.toLowerCase() === 'g') {
        e.preventDefault()
        this.step(!e.shiftKey)
      }
    })
    // A click inside the bar is not a click on the terminal.
    this.bar.addEventListener('mousedown', (e) => e.stopPropagation())
  }

  get isOpen(): boolean {
    return !this.bar.hidden
  }

  /** Shows the bar with what is selected in the terminal (if any) as the first search, and takes the keyboard. */
  open(): void {
    const selected = this.term.getSelection().trim()
    if (selected && !selected.includes('\n') && selected.length <= 200) this.input.value = selected
    this.bar.hidden = false
    this.input.focus()
    this.input.select()
    if (this.input.value) this.search(false)
  }

  close(): void {
    if (this.bar.hidden) return
    this.bar.hidden = true
    this.addon.clearDecorations()
    this.count.textContent = ''
    this.term.focus()
  }

  /** The next or previous match, from the bar's field (Cmd G and Shift Cmd G work with the bar closed too). */
  step(forward: boolean): void {
    if (!this.input.value) return
    if (forward) this.addon.findNext(this.input.value, { decorations: DECORATIONS })
    else this.addon.findPrevious(this.input.value, { decorations: DECORATIONS })
  }

  private search(incremental: boolean): void {
    if (!this.input.value) {
      this.addon.clearDecorations()
      this.count.textContent = ''
      return
    }
    this.addon.findNext(this.input.value, { incremental, decorations: DECORATIONS })
  }
}
