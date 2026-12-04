import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { useToasts, pressUndo } from './toast'
import { actionWords, announce, foldedLine, movedLine, runAction } from './topicActions'
import { topicsApi } from './topicsApi'

const realFetch = globalThis.fetch
const calls: { url: string; method: string; body: Record<string, unknown> }[] = []
let answer: (url: string) => { status: number; body: unknown } = () => ({ status: 200, body: {} })

beforeEach(() => {
  calls.length = 0
  useToasts.setState({ toasts: [] })
  globalThis.fetch = (async (input: unknown, init?: RequestInit) => {
    const url = String(input)
    calls.push({ url, method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : {} })
    const a = answer(url)
    return new Response(JSON.stringify(a.body), { status: a.status, headers: { 'content-type': 'application/json' } })
  }) as typeof fetch
})
afterEach(() => {
  globalThis.fetch = realFetch
})

const ok = (extra: Record<string, unknown> = {}) => ({ status: 200, body: { ok: true, rev: 5, topics: [{ id: 't1', tag: 'quote', name: 'Supplier quote', state: 'open', kept_open: false, message_count: 3, folded: false, needs_owner: false, running: false, created_at: '', last_activity_at: '' }], ...extra } })

describe('the words for an action on a topic', () => {
  test('every refusal in the contract has its own sentence, and an unknown code never shows as a code', () => {
    for (const code of ['bad_name', 'bad_messages', 'topics_off', 'unknown_topic', 'unknown_message', 'same_topic', 'changed', 'already_undone']) {
      const words = actionWords(new (require('./hqAuth').HqHttpError)(code, 422))
      expect(words).not.toBe(code)
      expect(words.length).toBeGreaterThan(10)
    }
    expect(actionWords(new Error('boom'))).toBe("That didn't work. Try again.")
  })

  test('the fold and move lines count the messages', () => {
    expect(foldedLine(1, 'Supplier quote')).toBe('Folded 1 message into Supplier quote')
    expect(foldedLine(3, 'Supplier quote')).toBe('Folded 3 messages into Supplier quote')
    expect(movedLine(2)).toBe('Moved 2 messages out')
  })
})

describe('running an action', () => {
  test('a fold that went through says so, with Undo when the server gave an undo event', async () => {
    answer = () => ok({ undo_event: 9 })
    const out = await runAction(() => topicsApi.fold(['a', 'b', 'c'], { new: { name: 'Supplier quote' } }), (r) => foldedLine(3, r.topics[0].name))
    expect(out.ok).toBe(true)
    expect(calls[0]).toMatchObject({ url: '/api/topics/fold', method: 'POST' })
    expect(calls[0].body).toMatchObject({ message_ids: ['a', 'b', 'c'], into: { new: { name: 'Supplier quote' } } })
    expect(typeof calls[0].body.client_op_id).toBe('string')
    const [toast] = useToasts.getState().toasts
    expect(toast.text).toBe('Folded 3 messages into Supplier quote')
    expect(toast.undo).toBeDefined()
  })

  test('an action with no undo event gets a plain line', async () => {
    answer = () => ok()
    await runAction(() => topicsApi.rename('t1', 'Supplier quote'), () => 'Renamed')
    expect(useToasts.getState().toasts[0].undo).toBeUndefined()
  })

  test('a refused action is read out loud, in words, and kept until closed', async () => {
    answer = () => ({ status: 422, body: { error: 'bad_name' } })
    const out = await runAction(() => topicsApi.rename('t1', ''), () => 'Renamed')
    expect(out).toEqual({ ok: false, words: 'A topic name needs between 1 and 80 characters.' })
    expect(useToasts.getState().toasts[0]).toMatchObject({ kind: 'alert', text: 'A topic name needs between 1 and 80 characters.' })
  })

  test('quiet leaves the success line to the caller', async () => {
    answer = () => ok({ undo_event: 1 })
    await runAction(() => topicsApi.keepOpen('t1', true), () => 'x', true)
    expect(useToasts.getState().toasts).toHaveLength(0)
  })
})

describe('Undo', () => {
  test('pressing it posts the event and says it is undone', async () => {
    answer = () => ok({ undo_event: 9 })
    const id = announce('Folded', { rev: 5, undoEvent: 9, topics: [] })
    expect(await pressUndo(id)).toBe('restored')
    expect(calls.at(-1)).toMatchObject({ url: '/api/topics/events/9/undo', method: 'POST' })
    expect(useToasts.getState().toasts[0].text).toBe('Undone')
  })

  test('when a later action touched the same topics it says so instead of "too late"', async () => {
    const id = announce('Folded', { rev: 5, undoEvent: 9, topics: [] })
    answer = () => ({ status: 409, body: { error: 'changed' } })
    expect(await pressUndo(id)).toBe('failed')
    expect(useToasts.getState().toasts[0].text).toBe("Couldn't undo: something else touched these topics since.")
  })

  test('a second press says it was already undone', async () => {
    const id = announce('Folded', { rev: 5, undoEvent: 9, topics: [] })
    answer = () => ({ status: 409, body: { error: 'already_undone' } })
    await pressUndo(id)
    expect(useToasts.getState().toasts[0].text).toBe('That was already undone.')
  })
})
