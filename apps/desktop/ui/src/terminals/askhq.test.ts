import { expect, test } from 'bun:test'
import { AskModel, MAX_SCREEN_CHARS, screenText, type AskState, type BufferLike } from './askhq'

function buffer(rows: Array<string | { text: string; wrapped: true }>, baseY: number): BufferLike {
  return {
    length: rows.length,
    baseY,
    getLine: (y) => {
      const r = rows[y]
      if (r === undefined) return undefined
      const text = typeof r === 'string' ? r : r.text
      return { isWrapped: typeof r !== 'string', translateToString: () => text }
    },
  }
}

test('the screen is the visible rows and up to the scrollback limit above them', () => {
  const rows = Array.from({ length: 300 }, (_, i) => `line ${i}`)
  const out = screenText(buffer(rows, 250), 200).split('\n')
  expect(out[0]).toBe('line 50')
  expect(out.at(-1)).toBe('line 299')
  expect(screenText(buffer(['a', 'b'], 0), 200)).toBe('a\nb')
})

test('wrapped rows are joined, trailing blanks dropped and the newest text kept', () => {
  expect(screenText(buffer(['abc', { text: 'def', wrapped: true }, 'x', '', ''], 0))).toBe('abcdef\nx')
  const long = screenText(buffer(['y'.repeat(MAX_SCREEN_CHARS), 'END'], 0))
  expect(long.length).toBe(MAX_SCREEN_CHARS)
  expect(long.endsWith('END')).toBe(true)
})

test('the panel goes from thinking to an answer or an error, and ignores a second question while one is out', async () => {
  const seen: AskState['kind'][] = []
  let release: (a: string) => void = () => undefined
  let calls = 0
  const model = new AskModel(
    { hubAsk: () => (calls++, new Promise<string>((r) => (release = r))) },
    (s) => seen.push(s.kind),
  )
  const first = model.ask('  Why stuck?  ', 'screen', 'api')
  void model.ask('again', 'screen', 'api')
  expect(calls).toBe(1)
  release('<b>fine</b>')
  await first
  expect(model.state).toEqual({ kind: 'answered', answer: '<b>fine</b>' })
  expect(seen).toEqual(['thinking', 'answered'])

  const failing = new AskModel({ hubAsk: () => Promise.reject(new Error('no HQ')) }, () => undefined, (e) => `failed: ${(e as Error).message}`)
  await failing.ask('q', '', 'api')
  expect(failing.state).toEqual({ kind: 'error', message: 'failed: no HQ' })
  await failing.ask('   ', '', 'api')
  expect(failing.state.kind).toBe('error')
})

test('an answer for the desk left behind is dropped, and the next desk can ask at once', async () => {
  const answers: Array<(v: string) => void> = []
  const model = new AskModel({ hubAsk: () => new Promise((r) => answers.push(r)) }, () => undefined)
  const first = model.ask('one', '', 'api')
  model.reset()
  expect(model.state).toEqual({ kind: 'idle' })
  const second = model.ask('two', '', 'web')
  answers[0]('about api')
  await first
  expect(model.state).toEqual({ kind: 'thinking' })
  answers[1]('about web')
  await second
  expect(model.state).toEqual({ kind: 'answered', answer: 'about web' })
})
