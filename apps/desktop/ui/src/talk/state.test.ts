import { expect, test } from 'bun:test'
import { apply, newTalk, percent, seconds, size } from './state'
import type { Shown } from './types'

const after = (...shown: Shown[]) => shown.reduce(apply, newTalk())

test('what is being said becomes a line when it has been said', () => {
  const during = after(
    { show: 'ready', microphone: 'm', speaker: 's', earbuds: true },
    { show: 'partial', text: 'what is' },
    { show: 'partial', text: 'what is on today' },
    { show: 'line', n: 1, who: 'owner', text: 'What is on today?' },
    { show: 'state', state: 'speaking' },
    { show: 'saying', text: 'Lunch at one.' },
    { show: 'saying', text: 'Then nothing.' },
  )
  expect(during.phase).toBe('on')
  expect(during.partial).toBe('')
  expect(during.saying).toBe('Lunch at one. Then nothing.')
  const done = [
    { show: 'line', n: 2, who: 'hq', text: 'Lunch at one. Then nothing.' } as const,
    { show: 'state', state: 'listening' } as const,
  ].reduce(apply, during)
  expect(done.saying).toBe('')
  expect(done.lines.map((l) => l.who)).toEqual(['owner', 'hq'])
})

test('an answer that was cut off before anything was heard leaves nothing', () => {
  const talk = after({ show: 'state', state: 'speaking' }, { show: 'saying', text: 'Well' }, { show: 'state', state: 'listening' })
  expect(talk.saying).toBe('')
  expect(talk.lines).toEqual([])
})

test('work goes from working to what came of it', () => {
  const talk = after(
    { show: 'handed', job: { id: '3', words: 'compare the quotes' } },
    { show: 'handed', job: { id: '5', words: 'send the invoice' } },
    { show: 'news', job: '5', came: 'needs_tap' },
  )
  expect(talk.jobs.map((j) => j.came)).toEqual(['working', 'needs_tap'])
})

test('work they had stopped leaves the list', () => {
  const talk = after(
    { show: 'handed', job: { id: '3', words: 'compare the quotes' } },
    { show: 'handed', job: { id: '5', words: 'send the invoice' } },
    { show: 'dropped', job: '5' },
  )
  expect(talk.jobs.map((j) => j.id)).toEqual(['3'])
})

test('a slip goes when the person speaks again', () => {
  const slip = after({ show: 'note', note: 'no_answer' })
  expect(slip.slip).toBe('no_answer')
  expect(apply(slip, { show: 'partial', text: 'again' }).slip).toBeNull()
})

test('sizes and waits are short', () => {
  expect(size(602_042_405)).toBe('602 MB')
  expect(percent({ total: 0, fetched: 0 })).toBe(0)
  expect(percent({ total: 200, fetched: 199 })).toBe(99)
  expect(seconds(1249)).toBe('1.2')
})
