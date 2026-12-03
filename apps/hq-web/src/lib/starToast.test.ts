import { afterEach, beforeEach, expect, test } from 'bun:test'
import { STAR_TOAST_LIMIT, nextStarToast, rememberStarToast, starToastsShown } from './starToast'

const g = globalThis as unknown as { window?: unknown }
const original = g.window
const store = new Map<string, string>()
// The stub is put back after each test: other test files share this process and read the real window.
afterEach(() => {
  g.window = original
})
beforeEach(() => {
  store.clear()
  g.window = {
    localStorage: {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    },
  }
})

test('a fresh device shows the toast for the first three stars only', () => {
  for (let i = 0; i < STAR_TOAST_LIMIT; i++) {
    expect(nextStarToast()).toBe(true)
    rememberStarToast()
  }
  expect(starToastsShown()).toBe(STAR_TOAST_LIMIT)
  expect(nextStarToast()).toBe(false)
})

test('a garbled count counts as none', () => {
  store.set('hq-star-toasts', 'not a number')
  expect(starToastsShown()).toBe(0)
})

test('blocked storage never shows the toast', () => {
  g.window = {
    localStorage: {
      getItem: () => {
        throw new Error('blocked')
      },
      setItem: () => {
        throw new Error('blocked')
      },
    },
  }
  expect(nextStarToast()).toBe(false)
  expect(() => rememberStarToast()).not.toThrow()
})
