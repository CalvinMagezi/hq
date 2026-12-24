import { afterEach, beforeEach, expect, test } from 'bun:test'
import { clearNoteDrafts, dropNoteDraft, flushNoteDrafts, keepNoteDraft, loadNoteDrafts, MAX_NOTE_DRAFTS, NOTE_DRAFTS_KEY, noteDraft } from './noteDrafts'
import { resetForTest } from './savedCopy'

const store = new Map<string, string>()
const KEY = `${NOTE_DRAFTS_KEY}:hq-a`
const saved = () => JSON.parse(store.get(KEY) ?? '{}') as Record<string, { text: string; base?: string }>
const globals = globalThis as { localStorage?: unknown }
let before: unknown

beforeEach(() => {
  before = globals.localStorage
  globals.localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  }
  resetForTest('hq-a')
  clearNoteDrafts()
  store.clear()
})
afterEach(() => {
  clearNoteDrafts()
  resetForTest(null)
  globals.localStorage = before
})

test('typed text is written down with the version it was typed over', () => {
  keepNoteDraft('a.md', 'half', 'v1')
  keepNoteDraft('a.md', 'half typed', 'v1')
  flushNoteDrafts()
  expect(saved()['a.md']).toMatchObject({ text: 'half typed', base: 'v1' })
})

test('a page that opens later finds it, and a saved note leaves nothing behind', () => {
  store.set(KEY, JSON.stringify({ 'a.md': { text: 'from a closed tab', base: 'v1', at: 1 } }))
  loadNoteDrafts()
  expect(noteDraft('a.md')?.text).toBe('from a closed tab')
  dropNoteDraft('a.md')
  expect(noteDraft('a.md')).toBeNull()
  expect(store.has(KEY)).toBe(false)
})

test('another tab keeps its own note', () => {
  keepNoteDraft('mine.md', 'mine')
  store.set(KEY, JSON.stringify({ 'theirs.md': { text: 'theirs', at: 5 } }))
  flushNoteDrafts()
  expect(Object.keys(saved()).sort()).toEqual(['mine.md', 'theirs.md'])
})

test('nothing is written after a wipe', () => {
  keepNoteDraft('a.md', 'secret')
  clearNoteDrafts()
  flushNoteDrafts()
  expect(store.size).toBe(0)
  expect(noteDraft('a.md')).toBeNull()
})

test('the oldest go first past the cap', () => {
  store.set(KEY, JSON.stringify(Object.fromEntries(Array.from({ length: MAX_NOTE_DRAFTS }, (_, i) => [`n${i}.md`, { text: 'x', at: i + 1 }]))))
  keepNoteDraft('new.md', 'newest')
  flushNoteDrafts()
  expect(Object.keys(saved())).toHaveLength(MAX_NOTE_DRAFTS)
  expect(saved()['new.md'].text).toBe('newest')
  expect(saved()['n0.md']).toBeUndefined()
})
