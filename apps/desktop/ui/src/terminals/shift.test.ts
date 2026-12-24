import { describe, expect, test } from 'bun:test'
import {
  AWAY_MS,
  AwayWatch,
  formatShiftRange,
  formatSpend,
  formatWaitingSince,
  headlineParts,
  headlineText,
  isEmptyShift,
  isShiftKey,
  parseDeskSpend,
  parseShift,
  shiftSince,
  shouldShowShift,
  startOfToday,
} from './shift'

describe('parseShift', () => {
  test('returns an empty report for older HQs with no desks field or non-object payloads', () => {
    for (const raw of [null, undefined, 'bad', 42, [], {}, { summary: 'ok' }, { desks: null }]) {
      const r = parseShift(raw)
      expect(isEmptyShift(r)).toBe(true)
      expect(r.finished).toEqual([])
      expect(r.failed).toEqual([])
      expect(r.waiting).toEqual([])
    }
  })

  test('parses valid desks and skips malformed entries defensively', () => {
    const r = parseShift({
      desks: {
        finished: [
          { session_id: 's-1', label: 'Fix login', harness: 'claude', task_display_id: 'T-12', status: 'done', ended_at: '2026-12-10T06:00:00Z' },
          { session_id: '', label: 'Missing id', harness: 'claude', status: 'done' },
          { session_id: 's-bad', label: '   ', harness: 'codex', status: 'done' },
          null,
          'not-an-object',
        ],
        finished_total: 3,
        failed: [{ session_id: 's-2', label: 'Nightly build', harness: 'codex', status: 'failed' }],
        failed_total: 1,
        waiting: [{ session_id: 's-3', label: 'Package release', harness: 'claude', status: 'waiting', waiting_since: '2026-12-10T07:46:00Z' }],
        waiting_total: 'bad',
      },
    })
    expect(r.finished).toHaveLength(1)
    expect(r.finished[0]).toEqual({
      sessionId: 's-1',
      label: 'Fix login',
      harness: 'claude',
      taskDisplayId: 'T-12',
      status: 'done',
      endedAt: '2026-12-10T06:00:00Z',
      waitingSince: undefined,
    })
    expect(r.finishedTotal).toBe(3)
    expect(r.failed).toHaveLength(1)
    expect(r.failedTotal).toBe(1)
    expect(r.waiting).toHaveLength(1)
    expect(r.waitingTotal).toBe(1)
  })
})

describe('parseDeskSpend', () => {
  // s-9 is a desk outside the report: its spend must not be counted.
  const IDS = new Set(['s-1', 's-2', 's-3', 's-4'])
  test('sums valid spent_usd values and ignores malformed entries', () => {
    expect(
      parseDeskSpend({
        sessions: [
          { session_id: 's-1', spent_usd: 1.25, cap_usd: 5, paused: false },
          { session_id: 's-2', spent_usd: 0.45, cap_usd: 5, paused: false },
          { session_id: 's-3', spent_usd: -1 },
          { session_id: 's-4', spent_usd: 'NaN' },
          { session_id: 's-9', spent_usd: 40 },
          null,
        ],
      }, IDS),
    ).toBeCloseTo(1.7, 5)
  })

  test('returns null when spend is absent, empty, or zero', () => {
    expect(parseDeskSpend(null, IDS)).toBeNull()
    expect(parseDeskSpend({}, IDS)).toBeNull()
    expect(parseDeskSpend({ sessions: [] }, IDS)).toBeNull()
    expect(parseDeskSpend({ sessions: [{ session_id: 's-1', spent_usd: 0 }] }, IDS)).toBeNull()
  })
})

describe('headline wording', () => {
  const empty = parseShift({})

  test('uses singular and plural forms accurately', () => {
    expect(headlineText({ ...empty, finishedTotal: 3, waitingTotal: 1 })).toBe('3 things finished, 1 needs you.')
    expect(headlineText({ ...empty, finishedTotal: 1, waitingTotal: 2 })).toBe('1 thing finished, 2 need you.')
    expect(headlineText({ ...empty, finishedTotal: 2, failedTotal: 1, waitingTotal: 1 })).toBe('2 things finished, 1 failed, 1 needs you.')
    expect(headlineText({ ...empty, failedTotal: 2 })).toBe('2 failed.')
    expect(headlineText({ ...empty, waitingTotal: 1 })).toBe('1 needs you.')
    expect(headlineText(empty)).toBe('')
  })

  test('marks only the word finished with the accent flag', () => {
    const parts = headlineParts({ ...empty, finishedTotal: 3, waitingTotal: 1 })
    expect(parts).toEqual([
      { text: '3 things ' },
      { text: 'finished', accent: true },
      { text: ', ' },
      { text: '1 needs you' },
      { text: '.' },
    ])
  })
})

describe('formatting helpers', () => {
  test('formats range, waiting time, and spend', () => {
    const from = new Date(2026, 11, 9, 18, 40).getTime()
    const to = new Date(2026, 11, 10, 8, 10).getTime()
    expect(formatShiftRange(from, to)).toBe('18:40 to 08:10')

    const localIso = new Date(2026, 11, 10, 7, 46).toISOString()
    expect(formatWaitingSince(localIso)).toBe('since 07:46')
    expect(formatWaitingSince('not-a-date')).toBe('')
    expect(formatWaitingSince(undefined)).toBe('')

    expect(formatSpend(1.7)).toBe('These helpers have spent $1.70 in all.')
    expect(formatSpend(null)).toBe('')
    expect(formatSpend(0)).toBe('')
  })
})

describe('away decision and shortcut', () => {
  test('shows shift only after at least AWAY_MS', () => {
    const now = 1_700_000_000_000
    expect(shouldShowShift(null, now)).toBe(false)
    expect(shouldShowShift(0, now)).toBe(false)
    expect(shouldShowShift(Number.NaN, now)).toBe(false)
    expect(shouldShowShift(now + 1000, now)).toBe(false)
    expect(shouldShowShift(now - AWAY_MS + 1, now)).toBe(false)
    expect(shouldShowShift(now - AWAY_MS, now)).toBe(true)
    expect(shouldShowShift(now - AWAY_MS * 3, now)).toBe(true)
  })

  test('falls back to start of today when no away time is stored', () => {
    const now = new Date(2026, 11, 10, 10, 48).getTime()
    expect(shiftSince(null, now)).toBe(startOfToday(now))
    expect(shiftSince(now + 1000, now)).toBe(startOfToday(now))
    const stored = new Date(2026, 11, 9, 18, 40).getTime()
    expect(shiftSince(stored, now)).toBe(stored)
  })

  test('matches only Shift Cmd Y', () => {
    const base = { metaKey: true, shiftKey: true, ctrlKey: false, altKey: false, code: 'KeyY' }
    expect(isShiftKey(base)).toBe(true)
    expect(isShiftKey({ ...base, shiftKey: false })).toBe(false)
    expect(isShiftKey({ ...base, altKey: true })).toBe(false)
    expect(isShiftKey({ ...base, code: 'KeyK' })).toBe(false)
  })
})

describe('AwayWatch', () => {
  const memory = () => {
    const kept = new Map<string, string>()
    return { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) }
  }
  const T = 1_700_000_000_000

  test('an absence is reported once, from when the person left', () => {
    const away = new AwayWatch(memory(), T)
    away.leaving(T + 5000)
    away.back(T + 5000 + AWAY_MS)
    expect(away.take()).toBe(T + 5000)
    expect(away.take()).toBeUndefined()
    away.back(T + 6000 + AWAY_MS)
    expect(away.take()).toBeUndefined()
  })

  test('a long stretch in another view of the window is not an absence', () => {
    const away = new AwayWatch(memory(), T)
    for (let at = T; at <= T + 2 * AWAY_MS; at += 1500) away.seen(at)
    away.back(T + 2 * AWAY_MS + 1500)
    expect(away.take()).toBeUndefined()
  })

  test('an absence kept from before the window was reopened still counts', () => {
    const storage = memory()
    new AwayWatch(storage, T)
    const later = new AwayWatch(storage, T + AWAY_MS)
    later.back(T + AWAY_MS)
    expect(later.take()).toBe(T)
  })
})
