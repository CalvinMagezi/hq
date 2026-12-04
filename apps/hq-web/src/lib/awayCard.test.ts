import { afterEach, beforeEach, expect, test } from 'bun:test'
import { AWAY_MIN_MS, AWAY_ROWS, awayView, readLeftAt, writeLeftAt } from './awayCard'
import type { NotificationItem } from './notificationsApi'

const HOUR = 60 * 60 * 1000
const item = (id: string, at: number, over: Partial<NotificationItem> = {}): NotificationItem => ({
  id,
  kind: 'value_item',
  category: 'task',
  title: `Update ${id}`,
  description: '',
  state: 'pending',
  created_at: new Date(at).toISOString(),
  metadata: {},
  actions: [],
  ...over,
})

const LEFT = Date.UTC(2026, 11, 3, 5, 0)
const NOW = LEFT + 4 * HOUR

test('no card on a first visit, and none after a short absence', () => {
  expect(awayView([item('a', LEFT + HOUR)], null, NOW)).toBeNull()
  expect(awayView([item('a', LEFT + 1000)], LEFT, LEFT + AWAY_MIN_MS - 1)).toBeNull()
})

test('no card when nothing new happened, and requests and old updates do not count', () => {
  const items = [
    item('old', LEFT - HOUR),
    item('ask', LEFT + HOUR, { kind: 'action_needed' }),
    item('done', LEFT + HOUR, { state: 'approved' }),
  ]
  expect(awayView(items, LEFT, NOW)).toBeNull()
})

test('three rows, newest first, then how many more', () => {
  const items = Array.from({ length: 5 }, (_, i) => item(String(i), LEFT + (i + 1) * 1000))
  const view = awayView(items, LEFT, NOW)
  expect(view?.rows.map((r) => r.id)).toEqual(['4', '3', '2'])
  expect(view?.rows).toHaveLength(AWAY_ROWS)
  expect(view?.more).toBe(2)
  expect(view?.since).toBe(LEFT)
})

const store = new Map<string, string>()
const g = globalThis as unknown as { window?: unknown }
const original = g.window
beforeEach(() => {
  store.clear()
  g.window = { localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) } }
})
afterEach(() => {
  g.window = original
})

test('when the person left is kept on the device and read back', () => {
  expect(readLeftAt()).toBeNull()
  writeLeftAt(LEFT)
  expect(readLeftAt()).toBe(LEFT)
  store.set('hq-away-seen', 'garbled')
  expect(readLeftAt()).toBeNull()
})

import { awayCardView, awayFolds, awayTime, foldLine } from './awayCard'
import type { TopicItem } from './topicsApi'

const card = (id: string, foldedAt: number, undoEvent?: number): TopicItem => ({
  kind: 'card',
  itemId: `card-${id}`,
  topic: { id, tag: id, name: id },
  foldId: `f-${id}`,
  count: 3,
  firstMessageId: '',
  lastMessageId: '',
  stretches: 0,
  needsOwner: false,
  running: false,
  foldedAt: new Date(foldedAt).toISOString(),
  lastActivityAt: new Date(foldedAt).toISOString(),
  undoEvent,
})

test('the fold line counts the topics folded since the person left, once each', () => {
  const items = [card('a', LEFT + 1000, 4), card('b', LEFT + 2000, 5), card('b', LEFT + 3000, 5), card('old', LEFT - HOUR, 1)]
  const f = awayFolds(items, LEFT, NOW)
  expect(f).toMatchObject({ topics: 2, undoEvents: [4, 5], undoable: true })
  expect(foldLine(f!)).toBe('Away 4 h 00 min. Folded into 2 topics.')
})

test('no fold line on a first visit, a short absence, or when nothing folded', () => {
  expect(awayFolds([card('a', LEFT + 1000)], null, NOW)).toBeNull()
  expect(awayFolds([card('a', LEFT + 1000)], LEFT, LEFT + AWAY_MIN_MS - 1)).toBeNull()
  expect(awayFolds([card('old', LEFT - HOUR)], LEFT, NOW)).toBeNull()
})

test('without the events that made the folds there is a line and no Undo', () => {
  const f = awayFolds([card('a', LEFT + 1000), card('b', LEFT + 2000, 5)], LEFT, NOW)
  expect(f).toMatchObject({ topics: 2, undoable: false })
  expect(awayFolds([card('a', LEFT + 1000)], LEFT, NOW)?.undoable).toBe(false)
})

test('the time away is hours and minutes, or minutes alone under an hour', () => {
  expect(awayTime(64 * 60_000)).toBe('1 h 04 min')
  expect(awayTime(45 * 60_000)).toBe('45 min')
})

test('one card carries either, both, or nothing', () => {
  const folds = awayFolds([card('a', LEFT + 1000, 4)], LEFT, NOW)
  expect(awayCardView(null, null, LEFT)).toBeNull()
  expect(awayCardView(null, folds, LEFT)).toMatchObject({ since: LEFT, rows: [], folds: { topics: 1 } })
  const rows = awayView([item('a', LEFT + 1000)], LEFT, NOW)
  expect(awayCardView(rows, folds, LEFT)?.rows).toHaveLength(1)
})
