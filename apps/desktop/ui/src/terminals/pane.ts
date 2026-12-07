// One terminal on screen: an xterm bound to one pane of the host. The host keeps the screen, so
// this object can be thrown away and made again at any time and the pane looks the same.
import { FitAddon } from '@xterm/addon-fit'
import { Unicode11Addon } from '@xterm/addon-unicode11'
import { WebglAddon } from '@xterm/addon-webgl'
import { Terminal } from '@xterm/xterm'
import type { Backend } from './api'
import type { PaneEvent } from './types'

const THEME = {
  background: '#16171a',
  foreground: '#d7d9de',
  cursor: '#d7d9de',
  selectionBackground: '#3b4a6b',
  black: '#2a2c31',
  brightBlack: '#5b5e66',
}

/** Option+Enter, which Claude Code and most shells take as a new line; Shift+Enter is sent as it. */
const NEWLINE = '\x1b\r'
const REOPEN_AFTER_MS = 500
const REOPEN_LIMIT = 3

function bytes(base64: string | undefined): Uint8Array {
  const raw = atob(base64 ?? '')
  const out = new Uint8Array(raw.length)
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i)
  return out
}

export interface PaneHooks {
  /** The shell ended cleanly: the pane should go. */
  finished(): void
  /** The pane was clicked or typed in. */
  focused(): void
}

export class PaneTerm {
  readonly el: HTMLDivElement
  private readonly inner: HTMLDivElement
  private readonly term: Terminal
  private readonly fit = new FitAddon()
  private disposed = false
  private ended = false
  private reopens = 0
  private lastSize = ''
  private opened = false
  /** Keys typed while the shell is still being attached; sent once it is. */
  private typed = ''
  private sizeTimer: ReturnType<typeof setTimeout> | undefined
  private note: HTMLDivElement | undefined

  constructor(
    readonly id: string,
    private readonly backend: Backend,
    private readonly hooks: PaneHooks,
    doc: Document,
  ) {
    this.el = doc.createElement('div')
    this.el.className = 'pane'
    this.el.dataset.pane = id
    this.inner = doc.createElement('div')
    this.inner.className = 'pane-term'
    this.el.append(this.inner)
    this.term = new Terminal({
      fontFamily: "'SF Mono', Menlo, Monaco, 'JetBrains Mono', monospace",
      fontSize: 13,
      lineHeight: 1.15,
      scrollback: 5000,
      cursorBlink: false,
      macOptionIsMeta: true,
      allowProposedApi: true,
      theme: THEME,
    })
    this.term.loadAddon(this.fit)
    this.term.loadAddon(new Unicode11Addon())
    this.term.unicode.activeVersion = '11'
    this.term.attachCustomKeyEventHandler((e) => {
      if (this.ended && e.type === 'keydown') {
        this.hooks.finished()
        return false
      }
      if (e.type === 'keydown' && e.key === 'Enter' && e.shiftKey && !e.metaKey && !e.ctrlKey) {
        this.send(NEWLINE)
        return false
      }
      return true
    })
    this.term.onData((data) => {
      this.hooks.focused()
      this.send(data)
    })
    this.term.onResize(() => this.sendSize())
    this.el.addEventListener('mousedown', () => this.hooks.focused())
  }

  /** Puts the terminal on the page and connects it to its pane. Call once the box has its size. */
  start(): void {
    this.term.open(this.inner)
    try {
      const gl = new WebglAddon()
      gl.onContextLoss(() => gl.dispose())
      this.term.loadAddon(gl)
    } catch {
      this.say('This computer cannot draw the terminal quickly; text may look wrong.')
    }
    this.refit()
    void this.connect()
  }

  private async connect(): Promise<void> {
    this.opened = false
    const size = `${this.term.rows}x${this.term.cols}`
    try {
      await this.backend.open(this.id, this.term.rows, this.term.cols)
      this.opened = true
      this.lastSize = size
      if (this.typed) {
        const early = this.typed
        this.typed = ''
        void this.backend.input(this.id, early).catch(() => undefined)
      }
      // The box may have settled on another size while the host was answering.
      if (`${this.term.rows}x${this.term.cols}` !== size) this.sendSize()
    } catch (e) {
      this.say(String(e))
    }
  }

  /** Fits the terminal to its box. The host is told by `onResize` when the size changed. */
  refit(): void {
    if (this.disposed || this.el.clientWidth === 0 || this.el.clientHeight === 0) return
    try {
      this.fit.fit()
    } catch {
      // The box has no size yet; the next layout asks again.
    }
  }

  private sendSize(): void {
    clearTimeout(this.sizeTimer)
    this.sizeTimer = setTimeout(() => {
      const size = `${this.term.rows}x${this.term.cols}`
      if (this.disposed || !this.opened || size === this.lastSize) return
      this.lastSize = size
      void this.backend.resize(this.id, this.term.rows, this.term.cols).catch(() => undefined)
    }, 40)
  }

  private send(data: string): void {
    if (!this.opened) {
      // A fresh pane takes keys before its shell is attached; keep them rather than drop them.
      if (this.typed.length < 65536) this.typed += data
      return
    }
    void this.backend.input(this.id, data)
  }

  focus(): void {
    this.term.focus()
  }

  /** What the host sent for this pane. */
  handle(event: PaneEvent): void {
    if (this.disposed) return
    switch (event.kind) {
      case 'scrollback':
      case 'screen':
        this.reopens = 0
        this.term.write(bytes(event.data))
        break
      case 'out':
        this.term.write(bytes(event.data))
        break
      case 'exit':
        if ((event.code ?? 0) === 0) {
          this.hooks.finished()
        } else {
          this.ended = true
          this.say(`Exited with code ${event.code}. Press any key to close.`)
        }
        break
      case 'closed':
        if (!this.ended) this.reconnect(event.reason ?? '')
        break
    }
  }

  /** The view ended but the shell did not: paint it again. */
  private reconnect(reason: string): void {
    if (this.reopens >= REOPEN_LIMIT) {
      this.say(`Disconnected: ${reason}`)
      return
    }
    this.reopens += 1
    setTimeout(() => {
      if (this.disposed || this.ended) return
      this.term.reset()
      void this.connect()
    }, REOPEN_AFTER_MS)
  }

  private say(text: string): void {
    this.note?.remove()
    this.note = this.el.ownerDocument.createElement('div')
    this.note.className = 'note'
    this.note.textContent = text
    this.el.append(this.note)
  }

  /** Takes the terminal off the page. The shell keeps running. */
  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    clearTimeout(this.sizeTimer)
    void this.backend.detach(this.id).catch(() => undefined)
    this.term.dispose()
    this.el.remove()
  }
}
