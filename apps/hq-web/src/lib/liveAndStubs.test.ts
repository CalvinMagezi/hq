import { expect, test } from 'bun:test'
import { liveAndStubs } from './chatApprovals'

test('only the oldest request is live', () => {
  expect(liveAndStubs(['a', 'b', 'c'])).toEqual({ live: ['a'], stubs: ['b', 'c'] })
  expect(liveAndStubs([])).toEqual({ live: [], stubs: [] })
})
