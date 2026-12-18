// Keys on their way to the shell, in the order typed. Calls to the app run on separate threads, so two
// sent together could arrive swapped (a line's Return ahead of its text); one goes at a time.
//
// Each piece the terminal produced stays its own write. Merging what was typed while a call was in
// flight turned a held key into one multi-character write: a held Space arrived as "   " instead of
// a stream of single spaces, and Claude Code's hold-Space voice input, which tells a held key from a
// paste by its single-character writes, never started. Only a long backlog is merged, to catch up.

/** Past this many waiting pieces the rest goes as one write. A held key repeats about 30 times a
 * second and a call takes a few milliseconds, so a backlog this long means the app is stalled. */
export const MAX_PIECES = 64

export class Outbox {
  private pieces: string[] = []
  private sending = false

  constructor(private readonly write: (data: string) => Promise<unknown>) {}

  /** Adds a piece; it is written after everything before it. */
  push(data: string): void {
    if (!data) return
    this.pieces.push(data)
    if (this.sending) return
    this.sending = true
    void this.drain()
  }

  private async drain(): Promise<void> {
    try {
      while (this.pieces.length) {
        const next = this.pieces.length > MAX_PIECES ? this.pieces.splice(0).join('') : (this.pieces.shift() as string)
        await this.write(next).catch(() => undefined)
      }
    } finally {
      this.sending = false
    }
  }
}
