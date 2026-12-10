// Centred modal over the stage that asks before ending a desk with an agent. Traps keyboard focus
// while open and stops Enter and Escape from reaching the terminal beneath it.

export interface EndDialogCallbacks {
  onEnd(): void
  onCancel(): void
}

export class EndDeskDialog {
  private readonly backdrop: HTMLDivElement
  private readonly titleEl: HTMLHeadingElement
  private readonly bodyEl: HTMLParagraphElement
  private readonly keepBtn: HTMLButtonElement
  private readonly endBtn: HTMLButtonElement
  private active: EndDialogCallbacks | undefined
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

    const actions = doc.createElement('div')
    actions.className = 'end-actions'
    this.keepBtn = this.makeButton('Keep it working', 'end-keep', () => this.finish(false))
    this.endBtn = this.makeButton('End the desk', 'end-confirm', () => this.finish(true))
    actions.append(this.keepBtn, this.endBtn)

    card.append(this.titleEl, this.bodyEl, actions)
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

  open(title: string, body: string, callbacks: EndDialogCallbacks): void {
    this.active = callbacks
    this.titleEl.textContent = title
    this.bodyEl.textContent = body
    this.backdrop.hidden = false
    this.keepBtn.focus()
  }

  close(): void {
    if (!this.active) return
    this.active = undefined
    this.backdrop.hidden = true
  }

  private finish(confirmed: boolean): void {
    const cb = this.active
    if (!cb) return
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
