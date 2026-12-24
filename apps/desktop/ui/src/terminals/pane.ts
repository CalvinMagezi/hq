// One terminal on screen: an xterm bound to one pane of the host. The host keeps the screen, so
// this object can be thrown away and made again at any time and the pane looks the same.
import { t as say } from '../../../../hq-web/src/strings'
import { plainError } from '../plainError'
import { FitAddon } from '@xterm/addon-fit'
import { Unicode11Addon } from '@xterm/addon-unicode11'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { WebglAddon } from '@xterm/addon-webgl'
import { type ITheme, Terminal } from '@xterm/xterm'
import type { Backend } from './api'
import { agentMark } from './agentmark'
import type { PaneEdge } from './desk'
import { FindBar } from './find'
import { addJumpButton } from './jump'
import { closesEndedPane } from './keyboard'
import { macKeyAction } from './keys'
import { Outbox } from './outbox'
import { screenText } from './askhq'
import { reopenDelay } from './retry'
import { clampStep, loadStep, saveStep, zoomKey } from './zoom'
import type { PaneEvent } from './types'

// The stage's own surface, so a terminal has no seam against the window around it (terminals.css --bg).
const THEME: ITheme = {
  background: '#231f20',
  foreground: '#e6e6e7',
  cursor: '#ffffff',
  selectionBackground: '#1f4a63',
  black: '#322e2f',
  brightBlack: '#8a8687',
}

const FONT_SIZE = 13

/** How terminals look: the built-in look, or the one a desktop mod turned on. New terminals start with it. */
export interface Look {
  theme: ITheme
  fontSize?: number
}
let look: Required<Look> = { theme: THEME, fontSize: FONT_SIZE }

/** Sets the look for every terminal made from now on; `null` goes back to the built-in one. Call
 * `applyLook` on the terminals already open. */
export function setLook(next: Look | null): void {
  look = { theme: next?.theme ?? THEME, fontSize: next?.fontSize ?? FONT_SIZE }
}
/** Steps added to the font size by Cmd + and Cmd -, for every terminal. */
let zoom = typeof localStorage === 'undefined' ? 0 : loadStep(localStorage)
const live = new Set<PaneTerm>()

/** The size a terminal draws at now. */
function size(): number {
  return look.fontSize + zoom
}

/** Changes the text size of every terminal: `1` larger, `-1` smaller, `0` back to normal. */
export function changeZoom(by: 1 | -1 | 0): void {
  const next = by === 0 ? 0 : clampStep(zoom + by)
  if (next === zoom) return
  zoom = next
  if (typeof localStorage !== 'undefined') saveStep(localStorage, zoom)
  for (const t of live) t.applyLook()
}

/** xterm.js queues what it is given and throws away everything past 50 MB. Well before that, the pane stops
 * feeding it, waits for it to catch up, and paints again from the host's own copy of the pane (its screen
 * and its last rows), which is what the person would have been left with. */
const CATCH_UP_BYTES = 12 * 1024 * 1024
/** A terminal out of sight that is sent more than this stops listening: parsing a build log nobody is watching
 * costs a core. Its shell and the host's copy go on, and showing it again paints that copy. */
const HIDDEN_LIMIT_BYTES = 4 * 1024 * 1024
/** Option+Enter, which Claude Code and most shells take as a new line; Shift+Enter is sent as it. */
const NEWLINE = '\x1b\r'
const REOPEN_LIMIT = 5
const TIP_MS = 10_000
/** Whether the person was told this computer draws slowly: once, not in every terminal they open. */
let slowSaid = false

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
  /** The Ask HQ button was pressed. */
  ask?(): void
  /** The header was double-clicked, or its "show all" button pressed. */
  maximize?(): void
}

export class PaneTerm {
  readonly el: HTMLDivElement
  private readonly head: HTMLDivElement | undefined
  private readonly markEl: HTMLSpanElement | undefined
  private readonly labelEl: HTMLSpanElement | undefined
  private readonly inner: HTMLDivElement
  private readonly term: Terminal
  private readonly fit = new FitAddon()
  private readonly find: FindBar
  private headerKey = ''
  private showAll: HTMLButtonElement | undefined
  private disposed = false
  private ended = false
  private reopens = 0
  private gaveUp = false
  private hidden = false
  private readonly outbox: Outbox
  private gl: WebglAddon | undefined
  private lastSize = ''
  private opened = false
  /** Keys typed while the shell is still being attached; sent once it is. */
  private typed = ''
  private sizeTimer: ReturnType<typeof setTimeout> | undefined
  private note: HTMLDivElement | undefined
  /** Bytes given to xterm that it has not parsed yet. */
  private queued = 0
  private catchingUp = false
  /** Output received while out of sight, and whether the pane stopped listening because of it. */
  private hiddenBytes = 0
  private stale = false
  private glRetries = 0
  /** Looking at a pane somebody else drives (a helper): it keeps its own size, takes no typing, and
   * its end is shown rather than closing the view. `takeOver` ends the watching. */
  private watching: boolean

  constructor(
    readonly id: string,
    private readonly backend: Backend,
    private readonly hooks: PaneHooks,
    doc: Document,
    options: { watching?: boolean } = {},
  ) {
    this.watching = options.watching ?? false
    this.outbox = new Outbox((data) => this.backend.input(this.id, data))
    this.el = doc.createElement('div')
    this.el.className = this.watching ? 'pane watching' : 'pane'
    this.el.dataset.pane = id
    if (!this.watching) {
      this.head = doc.createElement('div')
      this.head.className = 'pane-head'
      this.markEl = doc.createElement('span')
      this.markEl.className = 'pane-mark'
      this.labelEl = doc.createElement('span')
      this.labelEl.className = 'pane-label'
      this.head.append(this.markEl, this.labelEl)
      this.head.addEventListener('dblclick', (e) => {
        if (!(e.target as Element).closest('button, input, .find')) this.hooks.maximize?.()
      })
      this.el.append(this.head)
    }
    this.inner = doc.createElement('div')
    this.inner.className = 'pane-term'
    this.el.append(this.inner)
    this.term = new Terminal({
      fontFamily: "'JetBrains Mono', 'SF Mono', Menlo, Monaco, monospace",
      fontSize: size(),
      lineHeight: 1.15,
      scrollback: 5000,
      cursorBlink: false,
      macOptionIsMeta: true,
      allowProposedApi: true,
      theme: look.theme,
      disableStdin: this.watching,
    })
    this.term.loadAddon(this.fit)
    this.term.loadAddon(new Unicode11Addon())
    this.term.unicode.activeVersion = '11'
    // Cmd click opens a web link in the browser. The text is a program's output, so the app checks it
    // again (http and https only) and a plain click does nothing, as in Terminal and Ghostty.
    this.term.loadAddon(
      new WebLinksAddon((event, uri) => {
        if (event.metaKey) void this.backend.openUrl(uri).catch((e) => this.say(plainError(e)))
      }),
    )
    this.find = new FindBar(doc, this.head ?? this.el, this.term)
    this.term.loadAddon(this.find.addon)
    addJumpButton(doc, this.el, this.term)
    const ask = doc.createElement('button')
    ask.type = 'button'
    ask.className = 'pane-ask'
    ask.textContent = say('term_ask_hq')
    ask.title = say('term_ask_hint')
    ask.addEventListener('mousedown', (e) => {
      e.preventDefault()
      e.stopPropagation()
    })
    ask.addEventListener('click', () => this.hooks.ask?.())
    // In the header, where it takes its own room: floating over the corner it covered the find bar's buttons.
    ;(this.head ?? this.el).append(ask)
    this.term.attachCustomKeyEventHandler((e) => {
      // A helper's view is read only and holds the keyboard; Escape is the page's way out of it (xterm would swallow it).
      if (this.watching && e.key === 'Escape') return false
      if (this.ended && e.type === 'keydown' && closesEndedPane(e)) {
        this.hooks.finished()
        return false
      }
      if (e.type === 'keydown' && e.metaKey && !e.altKey && !e.ctrlKey) {
        const k = e.key.toLowerCase()
        // The page opens the Ask HQ panel for it; the terminal must not type it.
        if (k === 'a' && e.shiftKey) return false
        if (k === 'f' && !e.shiftKey) {
          e.preventDefault()
          this.find.open()
          return false
        }
        if (k === 'g') {
          e.preventDefault()
          this.find.step(!e.shiftKey)
          return false
        }
      }
      const by = zoomKey(e)
      if (by !== null) {
        e.preventDefault()
        changeZoom(by)
        return false
      }
      const action = macKeyAction(e)
      if (action) {
        // Mac editing keys (Cmd and Option with the arrows, Cmd Backspace, Cmd K): see keys.ts.
        e.preventDefault()
        if ('clear' in action) this.term.clear()
        else if ('scroll' in action) action.scroll === 'bottom' ? this.term.scrollToBottom() : this.term.scrollToTop()
        else this.send(action.send)
        return false
      }
      if (e.key === 'Enter' && e.shiftKey && !e.metaKey && !e.ctrlKey) {
        // The browser raises keydown, keypress and keyup for it. xterm turns a keypress into a plain
        // Return, which Claude Code takes as "send", so every one of them is swallowed and the newline
        // goes out once, on keydown.
        e.preventDefault()
        if (e.type === 'keydown') this.send(NEWLINE)
        return false
      }
      return true
    })
    // Only sends. `onData` also carries what the terminal says on its own (answers to a program's
    // queries, focus reports), including from a pane that is out of sight; letting that move focus
    // pulled the view back to an agent's tab. Focus follows clicks and the app's own commands.
    this.term.onData((data) => this.send(data))
    this.term.onResize(() => this.sendSize())
    this.el.addEventListener('mousedown', () => this.hooks.focused())
    live.add(this)
  }

  /** Puts the terminal on the page and connects it to its pane, once `ready` (the host is up).
   * Call once the box has its size. */
  start(ready: Promise<unknown> = Promise.resolve()): void {
    this.term.open(this.inner)
    this.drawFast()
    this.refit()
    this.measureWhenFontIsIn()
    void ready.then(() => (this.disposed ? undefined : this.connect()))
  }

  /** The bundled face loads on first use, after xterm has measured a cell in the fallback. Once it is in,
   * a changed family makes xterm measure again, and the box is fitted to the real cell. */
  private measureWhenFontIsIn(): void {
    const fonts = this.inner.ownerDocument.fonts
    if (!fonts) return
    void fonts.load(`${FONT_SIZE}px 'JetBrains Mono'`).then(() => {
      if (this.disposed) return
      const family = this.term.options.fontFamily
      this.term.options.fontFamily = 'monospace'
      this.term.options.fontFamily = family
      this.refit()
    }, () => undefined)
  }

  /** The fast renderer, which only a terminal that is on screen holds (the page keeps a few). */
  private drawFast(): void {
    if (this.gl) return
    try {
      const gl = new WebglAddon()
      gl.onContextLoss(() => {
        gl.dispose()
        if (this.gl !== gl) return
        this.gl = undefined
        // The graphics card was taken away (sleep, a display change): ask for it back, a few times.
        if (this.glRetries++ < 3) setTimeout(() => !this.disposed && !this.hidden && this.drawFast(), 300)
      })
      this.term.loadAddon(gl)
      this.gl = gl
    } catch {
      this.sayOnce(say('term_slow_draw'))
    }
  }

  /** Takes the terminal out of view but keeps it attached, so showing it again is instant. */
  hide(): void {
    if (this.hidden || this.disposed) return
    this.hidden = true
    this.hiddenBytes = 0
    this.el.style.display = 'none'
    this.gl?.dispose()
    this.gl = undefined
  }

  /** Brings a hidden terminal back and fits it to the box it now has. */
  reveal(): void {
    if (!this.hidden || this.disposed) return
    this.hidden = false
    this.glRetries = 0
    this.el.style.display = ''
    this.drawFast()
    this.refit()
    if (this.stale) {
      // It stopped listening while hidden: paint the host's copy, as after a flood.
      this.stale = false
      this.term.reset()
      void this.connect()
      return
    }
    this.term.refresh(0, this.term.rows - 1)
  }

  private async connect(): Promise<void> {
    this.opened = false
    const size = `${this.term.rows}x${this.term.cols}`
    try {
      // 0 by 0 asks the app to attach without resizing the pane.
      if (this.watching) await this.backend.open(this.id, 0, 0)
      else await this.backend.open(this.id, this.term.rows, this.term.cols)
      this.opened = true
      this.lastSize = size
      if (this.typed) {
        const early = this.typed
        this.typed = ''
        this.queue(early)
      }
      // The box may have settled on another size while the host was answering.
      if (`${this.term.rows}x${this.term.cols}` !== size) this.sendSize()
    } catch (e) {
      // The host may be starting again (after an update, or a wake from sleep): try again, a few times, instead of
      // leaving a blank terminal that takes keys and sends them nowhere. `reconnect` says why when it gives up.
      this.reconnect(plainError(e))
    }
  }

  /** Fits the terminal to its box. The host is told by `onResize` when the size changed. */
  refit(): void {
    if (this.watching || this.disposed || this.inner.clientWidth === 0 || this.inner.clientHeight === 0) return
    try {
      this.fit.fit()
    } catch {
      // The box has no size yet; the next layout asks again.
    }
  }

  /** Updates the thin header row when the pane's agent, label or state changes. */
  setHeader(doc: Document, agent: string | null, label: string, edge: PaneEdge): void {
    if (!this.head || !this.markEl || !this.labelEl) return
    const key = `${agent ?? ''}\0${label}\0${edge}`
    if (key === this.headerKey) return
    this.headerKey = key
    this.head.className = edge === 'idle' ? 'pane-head' : `pane-head ${edge}`
    this.markEl.replaceChildren(agentMark(doc, agent, false))
    this.labelEl.textContent = label
    this.labelEl.title = label
  }

  /** How many panes this one is in front of while it fills the stage (0 when it shares it). */
  setHiding(doc: Document, panes: number): void {
    if (!this.labelEl) return
    if (!panes) {
      this.showAll?.remove()
      this.showAll = undefined
      return
    }
    if (!this.showAll) {
      this.showAll = doc.createElement('button')
      this.showAll.type = 'button'
      this.showAll.className = 'pane-all'
      this.showAll.title = say('term_max_off')
      this.showAll.addEventListener('click', () => this.hooks.maximize?.())
      this.labelEl.after(this.showAll)
    }
    this.showAll.textContent = say('term_max_show_all', { count: panes })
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
    if (this.watching) return
    if (!this.opened) {
      // A fresh pane takes keys before its shell is attached; keep them rather than drop them.
      if (this.typed.length < 65536) this.typed += data
      return
    }
    this.queue(data)
  }

  /** Sends keys in the order they were typed, each piece as its own write (see outbox.ts). */
  private queue(data: string): void {
    this.outbox.push(data)
  }

  /** What this pane shows now, for Ask HQ: the visible rows and the recent scrollback. */
  screenText(): string {
    return screenText(this.term.buffer.active)
  }

  focus(): void {
    this.term.focus()
  }

  /** What is selected in the terminal, for its right-click menu. */
  selection(): string {
    return this.term.getSelection()
  }

  selectAll(): void {
    this.term.selectAll()
  }

  clearScrollback(): void {
    this.term.clear()
  }

  openFind(): void {
    this.find.open()
  }

  /** Paints the current look (a mod turned on or off) and fits the box to the new cell size. */
  applyLook(): void {
    if (this.disposed) return
    this.term.options.theme = look.theme
    if (this.term.options.fontSize !== size()) {
      this.term.options.fontSize = size()
      this.refit()
    }
  }

  /** Types text as if the owner typed it, for a mod's button. Kept until the shell is attached. */
  typeIn(text: string): void {
    if (!this.disposed) this.send(text)
  }

  /** Pastes as if it were pasted by hand (bracketed when the program asked for it). */
  paste(text: string): void {
    this.term.paste(text)
  }

  /** What the host sent for this pane. */
  handle(event: PaneEvent): void {
    if (this.disposed) return
    switch (event.kind) {
      case 'scrollback':
      case 'screen':
        this.reopens = 0
        this.gaveUp = false
        this.note?.remove()
        // A watched pane is drawn at the size it has, so what it shows lines up as it does there.
        if (this.watching && event.kind === 'screen' && event.rows && event.cols) this.term.resize(event.cols, event.rows)
        this.term.write(bytes(event.data))
        break
      case 'out':
        if (!this.stale) this.feed(bytes(event.data))
        break
      case 'exit':
        if (this.watching) {
          this.ended = true
          this.say(say('term_ended_code', { code: event.code ?? 0 }))
        } else if ((event.code ?? 0) === 0) {
          this.hooks.finished()
        } else {
          this.ended = true
          this.say(say('term_exited_code', { code: event.code ?? 0 }))
        }
        break
      case 'closed':
        if (!this.ended && !this.catchingUp && !this.stale) this.reconnect(event.reason ?? '')
        break
    }
  }

  /** Output goes to xterm with a count of what it has not parsed yet. A flood the page cannot keep up with
   * (a `cat` of a huge file) ends in `catchUp`, not in lost or garbled text. */
  private feed(data: Uint8Array): void {
    if (this.catchingUp) return
    if (this.hidden && (this.hiddenBytes += data.length) > HIDDEN_LIMIT_BYTES) {
      this.stale = true
      void this.backend.detach(this.id).catch(() => undefined)
      return
    }
    this.queued += data.length
    this.term.write(data, () => {
      this.queued -= data.length
    })
    if (this.queued > CATCH_UP_BYTES) this.catchUp()
  }

  private catchUp(): void {
    this.catchingUp = true
    this.say(say('term_catching_up'))
    void this.backend.detach(this.id).catch(() => undefined)
    const settle = (): void => {
      if (this.disposed) return
      if (this.queued > 0) {
        setTimeout(settle, 50)
        return
      }
      this.catchingUp = false
      this.term.reset()
      void this.connect()
    }
    settle()
  }

  /** Stops watching and drives the pane: fits it to the box and attaches again at that size. The
   * host then paints it for the new size. */
  takeOver(): void {
    if (!this.watching || this.disposed) return
    this.watching = false
    this.term.options.disableStdin = false
    this.el.classList.remove('watching')
    this.term.reset()
    this.refit()
    this.lastSize = ''
    void this.connect().then(() => this.term.focus())
  }

  /** The computer woke or the window came back: a pane that gave up on its view tries again. */
  wake(): void {
    if (this.disposed || this.ended || !this.gaveUp) return
    this.gaveUp = false
    this.reopens = 0
    this.term.reset()
    void this.connect()
  }

  /** The view ended but the shell did not: paint it again. */
  private reconnect(reason: string): void {
    if (this.reopens >= REOPEN_LIMIT) {
      this.gaveUp = true
      this.say(say('term_disconnected', { why: reason }))
      return
    }
    this.reopens += 1
    setTimeout(() => {
      if (this.disposed || this.ended) return
      this.term.reset()
      void this.connect()
    }, reopenDelay(this.reopens))
  }

  /** Said by the first terminal it happens to, for as long as it takes to read. Kept apart from `note`, which the
   * pane's first screen takes away at once. */
  private sayOnce(text: string): void {
    if (slowSaid) return
    slowSaid = true
    const tip = this.el.ownerDocument.createElement('div')
    tip.className = 'note'
    tip.textContent = text
    this.el.append(tip)
    setTimeout(() => tip.remove(), TIP_MS)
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
    live.delete(this)
    clearTimeout(this.sizeTimer)
    void this.backend.detach(this.id).catch(() => undefined)
    this.term.dispose()
    this.el.remove()
  }
}
