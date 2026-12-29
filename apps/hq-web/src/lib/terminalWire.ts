// What passes between xterm on the Terminals page and a pane on a computer. No DOM here, so it
// can be tested.

/** The bytes of a base64 field. xterm takes them as bytes, so a character split between two
 * replies is put back together by itself. */
export function bytes(base64: string): Uint8Array {
  const text = atob(base64)
  const out = new Uint8Array(text.length)
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i)
  return out
}

/** The part of xterm a repaint needs. */
export interface Paintable {
  resize(cols: number, rows: number): void
  reset(): void
  write(data: string | Uint8Array): void
}

/**
 * Draws the pane as it is now: the older rows, then the screen. The screen begins by clearing what
 * is in view, so the older rows are first pushed up out of view or the newest of them would go.
 */
export function repaint(term: Paintable, rows: number, cols: number, scrollback: Uint8Array, screen: Uint8Array): void {
  term.resize(cols, rows)
  term.reset()
  if (scrollback.length > 0) {
    term.write(scrollback)
    term.write('\r\n'.repeat(Math.max(0, rows - 1)))
  }
  term.write(screen)
}

// What a terminal says by itself when a program asks it something: device attributes, where the
// cursor is, a mode or colour or size, and whether it has the focus.
// eslint-disable-next-line no-control-regex
const ANSWER = /^(\x1b\[[?>]?[\d;]*[cnRt]|\x1b\[\??[\d;]*\$y|\x1b\[[IO]|\x1b\](?:4|1\d);[^\x07\x1b]*(?:\x07|\x1b\\)|\x1bP[\s\S]*\x1b\\)$/

/** Whether `data` is xterm's own answer to a program and not something the owner typed. */
export function isAnswer(data: string): boolean {
  return ANSWER.test(data)
}

export type KeyName = 'esc' | 'tab' | 'backtab' | 'up' | 'down' | 'left' | 'right' | 'enter' | 'newline' | 'interrupt'

const ARROWS: Partial<Record<KeyName, string>> = { up: 'A', down: 'B', right: 'C', left: 'D' }
const PLAIN: Partial<Record<KeyName, string>> = {
  esc: '\x1b',
  tab: '\t',
  backtab: '\x1b[Z',
  enter: '\r',
  // Return with Alt: a new line in the box of a coding agent, where a plain Return sends.
  newline: '\x1b\r',
  interrupt: '\x03',
}

/** What a key of the key bar types. `appCursor` is the mode a full screen program sets. */
export function keyBytes(key: KeyName, appCursor: boolean): string {
  const arrow = ARROWS[key]
  if (arrow) return `${appCursor ? '\x1bO' : '\x1b['}${arrow}`
  return PLAIN[key] ?? ''
}

/** What `data` types with Ctrl held: the control character of one letter, else `data` as it is. */
export function withCtrl(data: string): string {
  if (data.length !== 1) return data
  if (data === ' ') return '\x00'
  const code = data.toUpperCase().charCodeAt(0)
  return code >= 0x40 && code <= 0x5f ? String.fromCharCode(code - 0x40) : data
}

/** Characters of one request; the server refuses more than 64 KiB. */
export const CHUNK = 16_000

/**
 * Typing, sent one request at a time so it arrives in order. What is typed while one is on its way
 * goes in the next. When one fails the rest is dropped: keys that arrive minutes late are worse
 * than keys that are lost.
 */
export class Typist {
  private waiting = ''
  private sending = false

  constructor(
    private readonly send: (text: string) => Promise<unknown>,
    private readonly failed: (error: unknown) => void,
  ) {}

  type(text: string): void {
    this.waiting += text
    if (!this.sending) void this.drain()
  }

  private async drain(): Promise<void> {
    this.sending = true
    while (this.waiting) {
      let end = Math.min(CHUNK, this.waiting.length)
      // Not between the two halves of one character.
      const last = this.waiting.charCodeAt(end - 1)
      if (end < this.waiting.length && last >= 0xd800 && last <= 0xdbff) end -= 1
      const text = this.waiting.slice(0, end)
      this.waiting = this.waiting.slice(end)
      try {
        await this.send(text)
      } catch (e) {
        this.waiting = ''
        this.failed(e)
      }
    }
    this.sending = false
  }
}
