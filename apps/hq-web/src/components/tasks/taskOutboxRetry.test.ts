import { expect, test } from 'bun:test'
import { retryAfter } from './useTaskOutbox'

test('a waiting task is sent again soon, then less often, and never less than once a minute', () => {
  expect([0, 1, 2, 3, 4, 40].map(retryAfter)).toEqual([5000, 10_000, 20_000, 40_000, 60_000, 60_000])
})
