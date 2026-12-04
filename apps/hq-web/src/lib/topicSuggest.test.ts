import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { decline, declined, suggestionKey } from './topicSuggest'

const globals = globalThis as unknown as Record<string, unknown>
const store = new Map<string, string>()

beforeEach(() => {
  store.clear()
  globals.window = {
    localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) },
  }
})
afterEach(() => {
  delete globals.window
})

describe('Not now on a fold suggestion', () => {
  test('is remembered for that subject, in any case and spacing, and for no other', () => {
    expect(declined('Supplier quote')).toBe(false)
    decline('Supplier quote')
    expect(declined('supplier  QUOTE ')).toBe(true)
    expect(declined('Personal website')).toBe(false)
    expect(suggestionKey('  A  B ')).toBe('a b')
  })
  test('keeps the newest two hundred and nothing else', () => {
    for (let i = 0; i < 205; i++) decline(`subject ${i}`)
    expect(declined('subject 0')).toBe(false)
    expect(declined('subject 204')).toBe(true)
  })
  test('with storage blocked it never throws, it just asks again', () => {
    globals.window = { localStorage: { getItem: () => { throw new Error('blocked') }, setItem: () => { throw new Error('blocked') } } }
    expect(() => decline('x')).not.toThrow()
    expect(declined('x')).toBe(false)
  })
})
