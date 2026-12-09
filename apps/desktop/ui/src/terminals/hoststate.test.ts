import { expect, test } from 'bun:test'
import { nextHostState } from './hoststate'

const clear = { misses: 0, shown: false }

test('one missed look is not shown, two in a row are', () => {
  const one = nextHostState(clear, false, true)
  expect(one.shown).toBe(false)
  expect(nextHostState(one, false, true).shown).toBe(true)
})

test('an answer clears it at once', () => {
  const down = nextHostState(nextHostState(clear, false, true), false, true)
  expect(nextHostState(down, true, true)).toEqual(clear)
})

test('nothing is said before the first start has settled', () => {
  expect(nextHostState(clear, false, false)).toEqual(clear)
})
