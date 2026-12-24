// Typing a new name in place, for a space or a terminal.
import { t as say } from '../../../../hq-web/src/strings'
import { el as h } from './el'

/** Swaps `label` for a text field. Enter keeps what was typed (empty goes back to the automatic name), Escape and
 * leaving the field unchanged keep the old name. `done` runs once the field is gone, whichever way it went. */
export function renameIn(doc: Document, label: HTMLElement, current: string, commit: (name: string | null) => void, done: () => void): void {
  const input = h(doc, 'input', 'rename', '', { type: 'text', spellcheck: 'false', autocomplete: 'off', 'aria-label': say('term_name') })
  input.value = current
  let finished = false
  const finish = (save: boolean) => {
    if (finished) return
    finished = true
    const typed = input.value.trim()
    // The field goes first, so the list may be drawn again at once with the new name.
    if (save && typed) label.textContent = typed
    input.replaceWith(label)
    if (save) commit(typed === '' ? null : typed)
    // The field gives the keyboard back; while it holds it, the page leaves the terminal alone.
    input.blur()
    done()
  }
  input.addEventListener('keydown', (e) => {
    e.stopPropagation()
    if (e.key === 'Enter') finish(true)
    else if (e.key === 'Escape') finish(false)
  })
  // Clicking away keeps what was typed, as in Finder; Escape is the way to give it up.
  input.addEventListener('blur', () => finish(input.value.trim() !== current.trim()))
  input.addEventListener('click', (e) => e.stopPropagation())
  label.replaceWith(input)
  input.focus()
  input.select()
}
