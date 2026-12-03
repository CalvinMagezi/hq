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
