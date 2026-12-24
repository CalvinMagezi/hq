// The "open a folder" box in the sidebar: a path field with suggestions, the recent folders and the Mac's own picker.
import { t as say } from '../../../../hq-web/src/strings'
import { errorLine } from '../plainError'
import type { Backend } from './api'
import { el as h } from './el'
import { folderName, wholePath } from './format'
import { icon } from './icons'
import * as recent from './recent'
import type { View } from './types'

const SUGGEST_MS = 120
const HOME = '~/'

export interface OpenFolderDeps {
  view(): View | undefined
  /** Draws what the host answered. */
  show(next: View): void
  /** Makes room for the field: the sidebar may be folded. */
  reveal(): void
  /** The box is gone and the keyboard is free. */
  closed(): void
}

export interface OpenFolder {
  open(): void
  close(): void
  /** Makes a space of `folder`, remembering it for the picker. */
  add(folder: string): Promise<void>
}

export function createOpenFolder(doc: Document, backend: Backend, deps: OpenFolderDeps): OpenFolder {
  const $ = <T extends HTMLElement>(id: string) => doc.getElementById(id) as T
  const box = $('new-space')
  const input = $<HTMLInputElement>('new-space-input')
  const error = $('new-space-error')
  const list = $('new-space-list')
  let recents = recent.load(localStorage)
  let timer: ReturnType<typeof setTimeout> | undefined
  let adding = false

  const failed = (e: unknown) => {
    error.textContent = errorLine(e)
  }

  function open(): void {
    deps.reveal()
    if (!box.hidden) {
      input.focus()
      input.select()
      return
    }
    box.hidden = false
    input.value = HOME
    error.textContent = ''
    input.focus()
    void suggest()
  }

  function close(): void {
    box.hidden = true
    list.replaceChildren()
    // Hidden is not blurred: without this the folder field kept the keyboard and the new terminal never got it.
    input.blur()
    deps.closed()
  }

  async function add(folder: string): Promise<void> {
    // A second Enter (or a double click on a folder) while the first is still being made would open the folder twice,
    // and two shells with it.
    if (adding) return
    adding = true
    try {
      deps.show(await backend.act({ type: 'new_space', folder }))
      recents = recent.remember(recents, folder)
      recent.save(localStorage, recents)
      close()
    } finally {
      adding = false
    }
  }

  async function suggest(): Promise<void> {
    const typed = wholePath(input.value)
    const found = await backend.complete(typed).catch(() => [])
    // Typed on, or closed, while the folders were being read: a newer look draws them.
    if (box.hidden || typed !== wholePath(input.value)) return
    const opened = deps.view()?.layout.spaces.map((sp) => sp.folder) ?? []
    const again = typed === HOME || typed === '' ? recent.offer(recents, opened) : []
    const previous = again.map((path) => {
      const row = h(doc, 'button', 'row recent', folderName(path), { type: 'button', title: path })
      row.prepend(icon(doc, 'folder', 13))
      row.addEventListener('click', () => void add(path).catch(failed))
      return row
    })
    const rows = found.map((path) => {
      const row = h(doc, 'button', 'row', folderName(path), { type: 'button', title: path })
      row.addEventListener('click', () => {
        input.value = `${path}/`
        input.focus()
        void suggest()
      })
      return row
    })
    const lead = previous.length > 0 ? [h(doc, 'div', 'group', say('term_recent')), ...previous, ...(rows.length > 0 ? [h(doc, 'div', 'group', say('term_folders'))] : [])] : []
    list.replaceChildren(...lead, ...rows)
  }

  /** Opens the Mac's folder panel and, when a folder is picked, makes a space of it. */
  async function choose(): Promise<void> {
    try {
      const picked = await backend.chooseFolder()
      if (!picked) {
        input.focus()
        return
      }
      await add(picked)
    } catch (e) {
      failed(e)
    }
  }

  input.addEventListener('input', () => {
    error.textContent = ''
    // The field starts as `~/`; a whole path typed or pasted after it replaces it.
    const whole = wholePath(input.value)
    if (whole !== input.value) input.value = whole
    clearTimeout(timer)
    timer = setTimeout(() => void suggest(), SUGGEST_MS)
  })
  input.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === 'o') {
      e.preventDefault()
      void choose()
    } else if (e.key === 'Escape') {
      e.preventDefault()
      if ((deps.view()?.layout.spaces.length ?? 0) > 0) close()
    } else if (e.key === 'Tab') {
      e.preventDefault()
      const path = list.querySelector('button')?.getAttribute('title')
      if (path) {
        input.value = `${path}/`
        void suggest()
      }
    } else if (e.key === 'Enter') {
      e.preventDefault()
      void add(wholePath(input.value)).catch(failed)
    }
  })
  $('choose-folder').addEventListener('click', () => void choose())
  $('choose-folder').prepend(icon(doc, 'folder', 14))
  $('add-space').append(icon(doc, 'plus', 14))
  $('add-space').addEventListener('click', () => (box.hidden ? open() : close()))

  return { open, close, add }
}
