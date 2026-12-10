import { expect, test } from 'bun:test'
import { hostStateWords } from './hostState'

const NOW = 1_800_000_000
const HOUR = 3600
const DAY = 24 * HOUR

test('an awake computer says Awake and this one says so too', () => {
  expect(hostStateWords('awake', NOW, NOW)).toEqual({ text: 'Awake', tone: 'ready' })
  expect(hostStateWords('here', null, NOW).text).toBe('This computer')
})

test('an asleep computer says how long ago it was seen', () => {
  expect(hostStateWords('asleep', NOW - 3 * HOUR, NOW)).toEqual({ text: 'Asleep (seen 3h ago)', tone: 'working' })
  expect(hostStateWords('asleep', NOW - 5 * 60, NOW).text).toBe('Asleep (seen 5 min ago)')
  expect(hostStateWords('asleep', NOW - 10, NOW).text).toBe('Asleep (seen just now)')
})

test('an offline computer says when it was last seen, or that it never was', () => {
  expect(hostStateWords('offline', NOW - 2 * DAY, NOW)).toEqual({ text: 'Offline (last seen 2 days ago)', tone: 'needs' })
  expect(hostStateWords('offline', NOW - DAY, NOW).text).toBe('Offline (last seen 1 day ago)')
  expect(hostStateWords('offline', null, NOW).text).toBe('Offline (never seen)')
})

test('a state an older HQ does not send reads as offline, never blank', () => {
  expect(hostStateWords(undefined, undefined, NOW).text).toBe('Offline (never seen)')
})

test('a time in the future never reads as negative', () => {
  expect(hostStateWords('asleep', NOW + 500, NOW).text).toBe('Asleep (seen just now)')
})
