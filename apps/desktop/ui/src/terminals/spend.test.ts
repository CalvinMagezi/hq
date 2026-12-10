import { describe, expect, test } from 'bun:test'
import { spendBySession, spendLabel } from './spend'

describe('desk spend', () => {
  test('reads the route answer and skips rows it does not understand', () => {
    const m = spendBySession({ sessions: [{ session_id: 'hs-a', spent_usd: 1.2, cap_usd: 5, paused: false }, { session_id: 7 }, null] })
    expect([...m.keys()]).toEqual(['hs-a'])
    expect(spendBySession(null).size).toBe(0)
    expect(spendBySession({ sessions: 'no' }).size).toBe(0)
  })

  test('says what was spent, against the cap when there is one', () => {
    expect(spendLabel({ spent: 1.2, cap: null, paused: false })).toBe('$1.20')
    expect(spendLabel({ spent: 1.2, cap: 5, paused: false })).toBe('$1.20 of $5')
    expect(spendLabel({ spent: 5.1, cap: 5, paused: true })).toBe('$5 cap reached')
    expect(spendLabel({ spent: 0.001, cap: null, paused: false })).toBe('')
    expect(spendLabel(undefined)).toBe('')
  })
})
