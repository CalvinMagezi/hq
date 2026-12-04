import { expect, test } from 'bun:test'
import { clearedNote } from './notificationsApi'

test('HQ gets its own words back, and nothing for the tidy or an absent reason', () => {
  expect(clearedNote('hq_cleared:hq_judged: the PR it asked about merged')).toBe('the PR it asked about merged')
  expect(clearedNote('hq_cleared:stale: backlog from last week')).toBe('backlog from last week')
  expect(clearedNote('auto_tidy:stale')).toBeNull()
  expect(clearedNote(undefined)).toBeNull()
})
