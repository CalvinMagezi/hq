import type { Terminal } from '@xterm/xterm'
import { ClipboardPaste, Copy, CornerDownLeft, Minus, Plus, X } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type PointerEvent, type ReactNode } from 'react'
import { HqHttpError } from '~/lib/hqAuth'
import { resizeTerminal, typeInTerminal, viewTerminal, type TerminalRef } from '~/lib/terminalsApi'
import { bytes, isAnswer, keyBytes, repaint, Typist, withCtrl, type KeyName } from '~/lib/terminalWire'
import { usePersistedState } from '~/lib/usePersistedState'
import { t, type StringKey } from '~/strings'

type Status = 'connecting' | 'on' | 'lost' | 'gone' | 'ended'
interface Size {
  rows: number
  cols: number
}

/** How long the computer may hold a request open while nothing is printed. */
const WAIT_MS = 15_000
const RETRY_MS = 1_000
const RETRY_MAX_MS = 10_000
/** A keyboard opening or a turned tablet changes the room several times in a row. */
const REFIT_MS = 250
const FONT = { def: 13, min: 9, max: 24 }
/** A character's width as a share of the text size, for the monospace faces below. */
const CELL_WIDTH = 0.6
const SMALLEST_TEXT = 8
const FAMILY = "'JetBrains Mono', 'SF Mono', Menlo, Monaco, monospace"
const THEME = { background: '#231f20', foreground: '#e6e6e7', cursor: '#ffffff', selectionBackground: '#1f4a63', black: '#322e2f', brightBlack: '#8a8687' }

/** The keys a tablet or phone keyboard does not have, or hides. */
const KEYS: { key: KeyName; text: () => ReactNode; label?: StringKey }[] = [
  { key: 'esc', text: () => t('screen_key_esc') },
  { key: 'tab', text: () => t('screen_key_tab') },
  { key: 'backtab', text: () => '⇧⇥', label: 'terminals_key_backtab' },
  { key: 'left', text: () => '←', label: 'terminals_key_left' },
  { key: 'up', text: () => '↑', label: 'terminals_key_up' },
  { key: 'down', text: () => '↓', label: 'terminals_key_down' },
  { key: 'right', text: () => '→', label: 'terminals_key_right' },
  { key: 'enter', text: () => t('screen_key_enter') },
  { key: 'newline', text: () => <CornerDownLeft size={18} aria-hidden="true" />, label: 'terminals_key_newline' },
  { key: 'interrupt', text: () => '^C', label: 'terminals_key_interrupt' },
]

/** A key press must not take the focus from the terminal, or the on-screen keyboard closes. */
const keepFocus = (e: PointerEvent) => e.preventDefault()

/** The text in view, for copying when nothing is selected: fingers select poorly in a terminal. */
function inView(term: Terminal): string {
  const buffer = term.buffer.active
  const lines: string[] = []
  for (let y = buffer.viewportY; y < buffer.viewportY + term.rows; y++) lines.push(buffer.getLine(y)?.translateToString(true) ?? '')
  return lines.join('\n').trimEnd()
}

/** xterm 6 does not scroll by touch, so a drag over the screen moves through the older rows. */
function scrollByFinger(box: HTMLElement, term: Terminal): () => void {
  let at: number | null = null
  let moved = 0
  const start = (e: TouchEvent) => {
    at = e.touches.length === 1 ? e.touches[0].clientY : null
    moved = 0
  }
  const move = (e: TouchEvent) => {
    if (at === null || e.touches.length !== 1) return
    const row = (term.element?.querySelector('.xterm-screen')?.clientHeight ?? 0) / term.rows
    if (!row) return
    const y = e.touches[0].clientY
    moved += at - y
    at = y
    const lines = Math.trunc(moved / row)
    if (lines) {
      term.scrollLines(lines)
      moved -= lines * row
    }
    e.preventDefault()
  }
  box.addEventListener('touchstart', start, { passive: true })
  box.addEventListener('touchmove', move, { passive: false })
  return () => {
    box.removeEventListener('touchstart', start)
    box.removeEventListener('touchmove', move)
  }
}

/** One terminal of one computer, live. Make it anew (`key`) for another terminal. */
export function TerminalView({ terminal }: { terminal: TerminalRef }) {
  const box = useRef<HTMLDivElement>(null)
  const root = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const refit = useRef<() => void>(() => {})
  const typeKeys = useRef<(data: string) => void>(() => {})
  const [status, setStatus] = useState<Status>('connecting')
  const [words, setWords] = useState('')
  const [note, setNote] = useState('')
  const [link, setLink] = useState<string | null>(null)
  const [fit, setFit] = usePersistedState('hq-terminal-fit', true)
  const [font, setFont] = usePersistedState('hq-terminal-font', FONT.def)
  const [ctrl, setCtrl] = useState(false)
  const ctrlHeld = useRef(false)
  const settings = useRef({ fit, font })
  settings.current = { fit, font }

  const holdCtrl = useCallback((on: boolean) => {
    ctrlHeld.current = on
    setCtrl(on)
  }, [])

  useEffect(() => {
    const ref = { host: terminal.host, pane: terminal.pane, desk: terminal.desk }
    let alive = true
    let cleanup = () => {}

    void (async () => {
      const [{ Terminal }, { FitAddon }, { Unicode11Addon }, { WebLinksAddon }] = await Promise.all([
        import('@xterm/xterm'),
        import('@xterm/addon-fit'),
        import('@xterm/addon-unicode11'),
        import('@xterm/addon-web-links'),
      ])
      if (!alive || !box.current) return
      const xterm = new Terminal({ fontFamily: FAMILY, fontSize: settings.current.font, lineHeight: 1.15, scrollback: 3000, macOptionIsMeta: true, allowProposedApi: true, theme: THEME })
      const fitter = new FitAddon()
      xterm.loadAddon(fitter)
      xterm.loadAddon(new Unicode11Addon())
      xterm.unicode.activeVersion = '11'
      // A link is shown first and opened by a second tap: the text is a program's output.
      xterm.loadAddon(new WebLinksAddon((_, uri) => /^https?:\/\//i.test(uri) && setLink(uri)))
      xterm.open(box.current)
      term.current = xterm

      let stream: number | undefined
      let next: number | undefined
      let over = false
      let request: AbortController | null = null
      /** The size the pane had before this screen changed it, and the size asked for. */
      let before: Size | null = null
      let asked: Size | null = null
      let painted: Size | null = null

      const typist = new Typist(
        (text) => typeInTerminal(ref, text),
        (e) => setNote(e instanceof Error ? e.message : ''),
      )
      typeKeys.current = (data) => {
        if (over) return
        setNote('')
        typist.type(data)
      }
      xterm.onData((data) => {
        // On a desktop app tab the app itself answers the program; a second answer would be typed.
        if (ref.desk && isAnswer(data)) return
        if (ctrlHeld.current && !isAnswer(data)) {
          holdCtrl(false)
          typeKeys.current(withCtrl(data))
        } else typeKeys.current(data)
      })
      xterm.attachCustomKeyEventHandler((e) => {
        if (e.key !== 'Enter' || !e.shiftKey || e.metaKey || e.ctrlKey) return true
        // A new line without sending. The browser raises keypress and keyup too, so all are swallowed.
        e.preventDefault()
        if (e.type === 'keydown') typeKeys.current(keyBytes('newline', false))
        return false
      })

      const giveBack = (closing: boolean) => {
        if (!before || !asked || !painted) return
        // Someone else sized it since: theirs stands.
        if (painted.rows !== asked.rows || painted.cols !== asked.cols) return
        asked = null
        painted = before
        void resizeTerminal(ref, before.rows, before.cols, closing).catch(() => undefined)
      }

      const sizeNow = () => {
        if (!alive || over || !painted || !box.current) return
        const { fit: fitted, font: size } = settings.current
        if (!fitted) {
          // At its own size: smaller text until its width fits, then it scrolls sideways.
          const room = box.current.clientWidth
          xterm.options.fontSize = Math.max(SMALLEST_TEXT, Math.min(size, Math.floor(room / (painted.cols * CELL_WIDTH))))
          if (asked) giveBack(false)
          request?.abort()
          return
        }
        xterm.options.fontSize = size
        const want = fitter.proposeDimensions()
        if (!want || !Number.isFinite(want.rows) || !Number.isFinite(want.cols)) return
        const rows = Math.max(2, want.rows)
        const cols = Math.max(2, want.cols)
        if (rows === painted.rows && cols === painted.cols) return
        asked = { rows, cols }
        void resizeTerminal(ref, rows, cols).then(
          // Ask again at once: the request now waiting would not notice until something is printed.
          () => request?.abort(),
          () => undefined,
        )
      }
      let timer = 0
      refit.current = () => {
        window.clearTimeout(timer)
        timer = window.setTimeout(sizeNow, REFIT_MS)
      }
      const watcher = new ResizeObserver(() => refit.current())
      watcher.observe(box.current)
      const untouch = scrollByFinger(box.current, xterm)

      let running = false
      const follow = async () => {
        if (running) return
        running = true
        let retry = RETRY_MS
        while (alive && !over && !document.hidden) {
          request = new AbortController()
          try {
            const reply = await viewTerminal(ref, { stream, from: next, rows: xterm.rows, cols: xterm.cols, wait_ms: WAIT_MS }, request.signal)
            if (!alive) break
            retry = RETRY_MS
            stream = reply.stream
            next = reply.next
            const first = painted === null
            painted = { rows: reply.rows, cols: reply.cols }
            before ??= painted
            // After what is still being drawn, so a repaint is never followed by older output.
            await new Promise<void>((done) => {
              xterm.write('', () => {
                if (reply.paint) repaint(xterm, reply.rows, reply.cols, bytes(reply.paint.scrollback), bytes(reply.paint.screen))
                else if (reply.output) xterm.write(bytes(reply.output))
                done()
              })
            })
            setStatus('on')
            setWords('')
            if (first) refit.current()
            if (reply.exit !== null) {
              over = true
              setStatus('ended')
            }
          } catch (e) {
            if (!alive) break
            if (request.signal.aborted) continue
            if (e instanceof HqHttpError && (e.status === 404 || e.status === 410)) {
              over = true
              setStatus('gone')
              break
            }
            setStatus('lost')
            setWords(e instanceof HqHttpError ? e.message : '')
            await new Promise((done) => window.setTimeout(done, retry))
            retry = Math.min(retry * 2, RETRY_MAX_MS)
          }
        }
        running = false
      }

      // A tablet put down stops asking, and gives the computer its size back.
      const seen = () => {
        if (document.hidden) {
          giveBack(true)
          request?.abort()
        } else {
          void follow()
          refit.current()
        }
      }
      const leaving = () => giveBack(true)
      document.addEventListener('visibilitychange', seen)
      window.addEventListener('pagehide', leaving)

      cleanup = () => {
        window.clearTimeout(timer)
        watcher.disconnect()
        untouch()
        document.removeEventListener('visibilitychange', seen)
        window.removeEventListener('pagehide', leaving)
        giveBack(true)
        request?.abort()
        term.current = null
        xterm.dispose()
      }
      void follow()
    })().catch((e) => {
      setStatus('lost')
      setWords(e instanceof Error ? e.message : '')
    })

    return () => {
      alive = false
      cleanup()
    }
  }, [terminal.host, terminal.pane, terminal.desk, holdCtrl])

  useEffect(() => refit.current(), [fit, font])

  // An iPad's keyboard lies over the page without resizing it, so the view ends where it begins.
  useEffect(() => {
    const view = window.visualViewport
    const el = root.current
    if (!view || !el) return
    const limit = () => {
      const covered = window.innerHeight - view.height > 80
      el.style.maxHeight = covered ? `${Math.max(160, view.height + view.offsetTop - el.getBoundingClientRect().top)}px` : ''
    }
    view.addEventListener('resize', limit)
    view.addEventListener('scroll', limit)
    return () => {
      view.removeEventListener('resize', limit)
      view.removeEventListener('scroll', limit)
    }
  }, [])

  const press = (key: KeyName) => {
    holdCtrl(false)
    typeKeys.current(keyBytes(key, term.current?.modes.applicationCursorKeysMode ?? false))
    term.current?.scrollToBottom()
  }
  const paste = async () => {
    try {
      const text = await navigator.clipboard.readText()
      if (text) term.current?.paste(text)
      setNote('')
    } catch {
      setNote(t('terminals_paste_failed'))
    }
  }
  const copy = async () => {
    const xterm = term.current
    if (!xterm) return
    try {
      await navigator.clipboard.writeText(xterm.getSelection() || inView(xterm))
      setNote(t('send_copied'))
    } catch {
      setNote(t('send_copy_failed'))
    }
  }

  const banner =
    status === 'connecting' ? t('terminals_connecting') : status === 'lost' ? words || t('terminals_lost') : status === 'gone' ? t('terminals_gone') : status === 'ended' ? t('terminals_ended') : note

  return (
    <div className="hq-term" ref={root}>
      <div className="hq-term-bar">
        <button type="button" className={`a-btn compact ${fit ? 'tonal' : 'quiet'}`} aria-pressed={fit} onClick={() => setFit(!fit)}>
          {t('terminals_fit')}
        </button>
        <button type="button" className="a-btn compact quiet" aria-label={t('terminals_smaller')} disabled={font <= FONT.min} onClick={() => setFont(Math.max(FONT.min, font - 1))}>
          <Minus size={18} aria-hidden="true" />
        </button>
        <button type="button" className="a-btn compact quiet" aria-label={t('terminals_larger')} disabled={font >= FONT.max} onClick={() => setFont(Math.min(FONT.max, font + 1))}>
          <Plus size={18} aria-hidden="true" />
        </button>
        <button type="button" className="a-btn compact quiet" onPointerDown={keepFocus} onClick={() => void copy()}>
          <Copy size={16} aria-hidden="true" />
          {t('screen_key_copy')}
        </button>
        <button type="button" className="a-btn compact quiet" onPointerDown={keepFocus} onClick={() => void paste()}>
          <ClipboardPaste size={16} aria-hidden="true" />
          {t('screen_key_paste')}
        </button>
      </div>
      <p className="hq-term-note a-body-sm" role="status">
        {banner}
      </p>
      {link && (
        <div className="hq-term-link">
          <span className="a-body-sm">{link}</span>
          <a className="a-btn compact tonal" href={link} target="_blank" rel="noopener noreferrer" onClick={() => setLink(null)}>
            {t('terminals_open_link')}
          </a>
          <button type="button" className="a-btn compact quiet" aria-label={t('terminals_close_link')} onClick={() => setLink(null)}>
            <X size={18} aria-hidden="true" />
          </button>
        </div>
      )}
      <div className="hq-term-screen" ref={box} />
      <div className="hq-term-keys a-keys" role="group" aria-label={t('terminals_keys')}>
        <button type="button" className={`a-key${ctrl ? ' is-held' : ''}`} aria-pressed={ctrl} onPointerDown={keepFocus} onClick={() => holdCtrl(!ctrl)}>
          {t('screen_key_ctrl')}
        </button>
        {KEYS.map(({ key, text, label }) => (
          <button key={key} type="button" className="a-key" aria-label={label ? t(label) : undefined} onPointerDown={keepFocus} onClick={() => press(key)}>
            {text()}
          </button>
        ))}
      </div>
    </div>
  )
}
