import { describe, expect, test } from 'bun:test'
import { lineClientId, lineOf, MAX_LINE, sendAnswerLine, type LineParts } from './askSend'

const parts = (over: Partial<LineParts> = {}): LineParts & { frames: object[]; queued: string[][] } => {
  const frames: object[] = []
  const queued: string[][] = []
  return {
    askId: 'ask-9',
    text: 'Yes, start the night until 07:00.',
    send: (f) => (frames.push(f), true),
    mainThread: async () => 'thread-main',
    queue: async (t, text, id) => (queued.push([t, text, id]), null),
    frames,
    queued,
    ...over,
  }
}

describe('the sentence an answer carries', () => {
  test('is trimmed, bounded and absent when empty or not text', () => {
    expect(lineOf({ send: '  Start the night.  ' }).send).toBe('Start the night.')
    expect(lineOf({ send: '   ' }).send).toBeNull()
    expect(lineOf({ send: 7 as unknown as string }).send).toBeNull()
    expect(lineOf({ send: 'x'.repeat(MAX_LINE + 50) }).send?.length).toBe(MAX_LINE)
    expect(lineOf({ refused: ' Not today. ' }).refused).toBe('Not today.')
    expect(lineOf(null)).toEqual({ send: null, refused: null })
    expect(lineOf({ send: null, refused: null })).toEqual({ send: null, refused: null })
  })

  test('goes to the one chat as the owner\u2019s own message with a client id the ask decides', async () => {
    const p = parts()
    expect(await sendAnswerLine(p)).toBe('sent')
    expect(p.frames).toHaveLength(1)
    expect(p.frames[0]).toMatchObject({ type: 'chat', content: 'Yes, start the night until 07:00.', thread_id: 'thread-main', client_id: lineClientId('ask-9') })
    expect(p.queued).toHaveLength(0)
    // Another send of the same ask repeats the id, which HQ drops.
    expect(lineClientId('ask-9')).toBe(lineClientId('ask-9'))
    expect(lineClientId('ask-9')).not.toBe(lineClientId('ask-10'))
  })

  test('waits in the outbox, under the same id, when the socket is down', async () => {
    const p = parts({ send: () => false })
    expect(await sendAnswerLine(p)).toBe('queued')
    expect(p.queued).toEqual([['thread-main', 'Yes, start the night until 07:00.', 'local-ask-ask-9']])
  })

  test('says it failed when there is no chat to send to, or the outbox refuses', async () => {
    expect(await sendAnswerLine(parts({ mainThread: async () => null }))).toBe('failed')
    expect(await sendAnswerLine(parts({ mainThread: async () => Promise.reject(new Error('down')) }))).toBe('failed')
    expect(await sendAnswerLine(parts({ send: () => false, queue: async () => 'The outbox is full.' }))).toBe('failed')
    expect(await sendAnswerLine(parts({ send: () => false, queue: async () => Promise.reject(new Error('no disk')) }))).toBe('failed')
  })
})
