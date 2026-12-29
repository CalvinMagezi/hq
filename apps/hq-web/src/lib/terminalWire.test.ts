import { describe, expect, test } from 'bun:test'
import { CHUNK, Typist, bytes, isAnswer, keyBytes, repaint, withCtrl } from './terminalWire'

describe('painting a pane', () => {
  const drawn = (scrollback: string) => {
    const calls: string[] = []
    const term = {
      resize: (cols: number, rows: number) => calls.push(`resize ${cols}x${rows}`),
      reset: () => calls.push('reset'),
      write: (d: string | Uint8Array) => calls.push(typeof d === 'string' ? d : new TextDecoder().decode(d)),
    }
    const enc = new TextEncoder()
    repaint(term, 4, 20, enc.encode(scrollback), enc.encode('screen'))
    return calls
  }

  test('pushes the older rows out of view before the screen clears it', () => {
    expect(drawn('old\r\n')).toEqual(['resize 20x4', 'reset', 'old\r\n', '\r\n\r\n\r\n', 'screen'])
  })

  test('writes only the screen when there are no older rows', () => {
    expect(drawn('')).toEqual(['resize 20x4', 'reset', 'screen'])
  })

  test('decodes bytes as they were', () => {
    expect([...bytes('G1sx4pQ=')]).toEqual([0x1b, 0x5b, 0x31, 0xe2, 0x94])
  })
})

describe('what xterm answers by itself', () => {
  test('is told apart from typing', () => {
    for (const answer of ['\x1b[?1;2c', '\x1b[>0;276;0c', '\x1b[12;40R', '\x1b[0n', '\x1b[?2004;1$y', '\x1b[I', '\x1b]11;rgb:2323/1f1f/2020\x1b\\', '\x1bP>|xterm.js\x1b\\']) {
      expect(isAnswer(answer)).toBe(true)
    }
    for (const typed of ['a', '\r', '\x1b', '\x1b[A', '\x1bOA', '\x1b[Z', '\x1b[200~text\x1b[201~', '\x1b\r', '\x1b[<0;1;1M', '\x1b[3~']) {
      expect(isAnswer(typed)).toBe(false)
    }
  })
})

describe('the key bar', () => {
  test('sends arrows in the mode the program set', () => {
    expect(keyBytes('up', false)).toBe('\x1b[A')
    expect(keyBytes('left', true)).toBe('\x1bOD')
    expect(keyBytes('backtab', false)).toBe('\x1b[Z')
  })

  test('holds Ctrl over one letter', () => {
    expect(withCtrl('c')).toBe('\x03')
    expect(withCtrl('R')).toBe('\x12')
    expect(withCtrl('[')).toBe('\x1b')
    expect(withCtrl('1')).toBe('1')
    expect(withCtrl('paste')).toBe('paste')
  })
})

describe('typing', () => {
  test('arrives in order, one request at a time', async () => {
    const sent: string[] = []
    let release = () => {}
    const typist = new Typist(
      (text) => {
        sent.push(text)
        return new Promise<void>((done) => (release = done))
      },
      () => {},
    )
    typist.type('l')
    typist.type('s')
    typist.type('\r')
    expect(sent).toEqual(['l'])
    release()
    await Promise.resolve()
    await Promise.resolve()
    expect(sent).toEqual(['l', 's\r'])
  })

  test('cuts a long paste without splitting a character, and drops the rest after a failure', async () => {
    const sent: string[] = []
    const typist = new Typist(async (text) => {
      sent.push(text)
    }, () => {})
    typist.type('a'.repeat(CHUNK - 1) + '😀b')
    for (let i = 0; i < 5; i++) await Promise.resolve()
    expect(sent.map((s) => s.length)).toEqual([CHUNK - 1, 3])

    let failures = 0
    let tries = 0
    const failing = new Typist(
      async () => {
        tries += 1
        throw new Error('gone')
      },
      () => (failures += 1),
    )
    failing.type('x'.repeat(CHUNK * 3))
    for (let i = 0; i < 5; i++) await Promise.resolve()
    expect([tries, failures]).toEqual([1, 1])
  })
})
