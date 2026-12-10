import { expect, test } from 'bun:test'
import { reopenDelay } from './retry'

test('the wait doubles from half a second and stops at four', () => {
  expect([1, 2, 3, 4, 5, 6].map(reopenDelay)).toEqual([500, 1000, 2000, 4000, 4000, 4000])
})

test('a count below one is the first wait', () => {
  expect(reopenDelay(0)).toBe(500)
  expect(reopenDelay(-3)).toBe(500)
})
