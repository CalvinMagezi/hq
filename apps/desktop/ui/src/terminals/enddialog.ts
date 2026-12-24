// Centred modal over the stage that asks before ending a desk with an agent. Traps keyboard focus
// while open and stops Enter and Escape from reaching the terminal beneath it.
import { t as say } from '../../../../hq-web/src/strings'
import { formatDeskChanges } from './desk'
import type { DeskChanges, FileChange } from './types'

export interface EndDialogCallbacks {
  onEnd(): void
  onCancel(): void
}

export class EndDeskDialog {
  private readonly backdrop: HTMLDivElement
  private readonly titleEl: HTMLHeadingElement
  private readonly bodyEl: HTMLParagraphElement
  private readonly changesEl: HTMLDivElement
  private readonly keepBtn: HTMLButtonElement
  private readonly endBtn: HTMLButtonElement
  private active: EndDialogCallbacks | undefined
  /** Monotonic token so a late changes response from a closed dialog is ignored. */
  private loadSeq = 0
  private readonly onKey: (e: KeyboardEvent) => void

  constructor(
    private readonly doc: Document,
    host: HTMLElement,
  ) {
    this.backdrop = doc.createElement('div')
    this.backdrop.className = 'end-backdrop'
    this.backdrop.hidden = true

    const card = doc.createElement('div')
    card.className = 'end-dialog'
    card.setAttribute('role', 'dialog')
    card.setAttribute('aria-modal', 'true')
    card.setAttribute('aria-labelledby', 'end-title')
    card.setAttribute('aria-describedby', 'end-body')

    this.titleEl = doc.createElement('h2')
    this.titleEl.id = 'end-title'
    this.titleEl.className = 'end-title'

    this.bodyEl = doc.createElement('p')
    this.bodyEl.id = 'end-body'
    this.bodyEl.className = 'end-body'

    this.changesEl = doc.createElement('div')
    this.changesEl.className = 'end-changes'

    const actions = doc.createElement('div')
    actions.className = 'end-actions'
    this.keepBtn = this.makeButton(say('term_keep_working'), 'end-keep', () => this.finish(false))
    this.endBtn = this.makeButton(say('term_end_helper'), 'end-confirm', () => this.finish(true))
    actions.append(this.keepBtn, this.endBtn)

    card.append(this.titleEl, this.bodyEl, this.changesEl, actions)
    this.backdrop.append(card)
    host.append(this.backdrop)

    this.backdrop.addEventListener('mousedown', (e) => {
      if (e.target === this.backdrop) this.finish(false)
    })
    this.onKey = (e) => this.handleKey(e)
    doc.addEventListener('keydown', this.onKey, true)
  }

  private makeButton(label: string, className: string, run: () => void): HTMLButtonElement {
    const btn = this.doc.createElement('button')
    btn.type = 'button'
    btn.className = className
    btn.textContent = label
    btn.addEventListener('click', run)
    return btn
  }

  get isOpen(): boolean {
    return this.active !== undefined
  }

  open(
    title: string,
    body: string,
    callbacks: EndDialogCallbacks,
    loadChanges?: () => Promise<DeskChanges>,
  ): void {
    this.active = callbacks
    this.loadSeq += 1
    const seq = this.loadSeq
    this.titleEl.textContent = title
    this.bodyEl.textContent = body
    this.changesEl.replaceChildren()
    this.backdrop.hidden = false
    this.keepBtn.focus()
    if (!loadChanges) return
    this.renderStatus(say('term_looking_folder'))
    loadChanges()
      .then((changes) => {
        if (this.loadSeq !== seq || !this.active) return
        this.renderChanges(changes)
      })
      .catch(() => {
        if (this.loadSeq !== seq || !this.active) return
        this.renderStatus(say('term_folder_unread'))
      })
  }

  private renderStatus(text: string): void {
    const note = this.doc.createElement('p')
    note.className = 'end-changes-note'
    note.textContent = text
    this.changesEl.replaceChildren(note)
  }

  private renderChanges(changes: DeskChanges): void {
    const view = formatDeskChanges(changes)
    if (view.rows.length === 0) {
      this.renderStatus(view.summary)
      return
    }
    const summary = this.doc.createElement('p')
    summary.className = 'end-changes-summary'
    summary.textContent = view.summary

    const list = this.doc.createElement('div')
    list.className = 'end-changes-list'
    for (const file of view.rows) {
      list.append(this.makeChangeRow(file))
    }
    if (view.more) {
      const more = this.doc.createElement('div')
      more.className = 'end-changes-more'
      more.textContent = view.more
      list.append(more)
    }
    this.changesEl.replaceChildren(summary, list)
  }

  private makeChangeRow(file: FileChange): HTMLDivElement {
    const row = this.doc.createElement('div')
    row.className = 'end-change-row'

    const path = this.doc.createElement('span')
    path.className = 'end-change-path'
    path.textContent = file.path
    path.title = file.path

    const counts = this.doc.createElement('span')
    counts.className = 'end-change-counts'
    if (file.added !== null && file.added > 0) {
      const added = this.doc.createElement('span')
      added.className = 'end-change-added'
      added.textContent = `+${file.added}`
      counts.append(added)
    }
    if (file.removed !== null && file.removed > 0) {
      const removed = this.doc.createElement('span')
      removed.className = 'end-change-removed'
      removed.textContent = `-${file.removed}`
      counts.append(removed)
    }
    row.append(path, counts)
    return row
  }

  close(): void {
    if (!this.active) return
    this.loadSeq += 1
    this.active = undefined
    this.backdrop.hidden = true
  }

  /** The safe answer, as Escape gives it. */
  keep(): void {
    this.finish(false)
  }

  private finish(confirmed: boolean): void {
    const cb = this.active
    if (!cb) return
    this.loadSeq += 1
    this.active = undefined
    this.backdrop.hidden = true
    if (confirmed) cb.onEnd()
    else cb.onCancel()
  }

  private handleKey(e: KeyboardEvent): void {
    if (!this.active) return
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      this.finish(false)
      return
    }
    if (e.key === 'Tab') {
      e.preventDefault()
      e.stopPropagation()
      const next = this.doc.activeElement === this.keepBtn ? this.endBtn : this.keepBtn
      next.focus()
      return
    }
    if (e.key === 'Enter' || e.key === ' ') {
      // Handled here in capture phase so neither keydown nor keypress reaches the terminal.
      e.preventDefault()
      e.stopPropagation()
      this.finish(this.doc.activeElement === this.endBtn)
      return
    }
    if (!e.metaKey) {
      e.preventDefault()
      e.stopPropagation()
    }
  }

  dispose(): void {
    this.doc.removeEventListener('keydown', this.onKey, true)
    this.backdrop.remove()
    this.active = undefined
  }
}
