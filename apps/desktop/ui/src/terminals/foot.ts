// The one line at the foot of the sidebar: what just happened, or what went wrong. An error used to
// stay there for good, long after the thing it was about worked again. Each source now has its own
// slot: a look that works again takes its error away, a failed press lapses, a "Copied" is brief.

/** Where a line came from: the timed look, or something the person did. */
export type Source = 'look' | 'press'

const NOTE_MS = 2500
/** Long enough to read a sentence and look up what it names. */
const ERROR_MS = 12000
/** Copied text longer than this is not repeated back. */
const ECHO_CHARS = 60

export interface FootEl {
  textContent: string | null
  title: string
}

export class Foot {
  private look = ''
  private press = ''
  private note = ''
  private lapse: ReturnType<typeof setTimeout> | undefined

  constructor(private readonly el: FootEl) {}

  /** Something went wrong. A look's error stays until a look works; a press's lapses by itself. */
  fail(source: Source, words: string): void {
    if (source === 'look') {
      this.look = words
      return this.draw()
    }
    this.note = ''
    this.press = words
    this.clearAfter(ERROR_MS)
  }

  /** `source` works again. */
  ok(source: Source): void {
    this[source] = ''
    this.draw()
  }

  /** A word that something was done. */
  say(words: string): void {
    this.press = ''
    this.note = words
    this.clearAfter(NOTE_MS)
  }

  private clearAfter(ms: number): void {
    clearTimeout(this.lapse)
    this.lapse = setTimeout(() => {
      this.note = ''
      this.press = ''
      this.draw()
    }, ms)
    this.draw()
  }

  private draw(): void {
    const words = this.note || this.press || this.look
    if (this.el.textContent === words) return
    this.el.textContent = words
    // The line is cut to a few rows; the whole of it is one hover away.
    this.el.title = words
  }

  dispose(): void {
    clearTimeout(this.lapse)
  }
}

/** Copied text as it is said back: itself when it is short and on one line, else `undefined`. */
export function echoOf(text: string): string | undefined {
  const one = text.trim()
  return one.length > 0 && one.length <= ECHO_CHARS && !one.includes('\n') ? one : undefined
}
