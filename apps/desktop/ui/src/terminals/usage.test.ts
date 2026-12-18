import { describe, expect, test } from 'bun:test'
import { UsageWatch, chipFor, parseReading, readable, spanText, FRESH_MS, RETRY_MS } from './usage'

const NOW = Date.parse('2026-12-18T08:00:00Z')
const claude = {
  account: 'max',
  confidence: 'live',
  windows: [
    { label: '5 hours', kind: 'five_hour', used_percent: 42, resets_at: '2026-12-18T10:10:00Z' },
    { label: '7 days', kind: 'weekly', used_percent: 83.4, resets_at: '2026-12-21T08:00:00Z' },
  ],
}

describe('which agents have an allowance to read', () => {
  test('every spelling folds to the agent, and agents with no reader show nothing', () => {
    expect(readable('claude')).toBe('claude')
    expect(readable('claude-code')).toBe('claude')
    expect(readable('agy')).toBe('antigravity')
    expect(readable('github-copilot')).toBe('copilot')
    expect(readable('opencode')).toBeNull()
    expect(readable('gemini')).toBeNull()
    expect(readable(null)).toBeNull()
    expect(readable('')).toBeNull()
  })
})

describe('a reading', () => {
  test('keeps only well-formed windows and never invents a number', () => {
    const r = parseReading({ confidence: 'live', windows: [{ label: 'x', kind: 'weekly', used_percent: 'lots' }, { kind: 'weekly' }, null] })
    expect(r.windows).toHaveLength(1)
    expect(r.windows[0].used_percent).toBeNull()
    expect(parseReading(null)).toEqual({ account: null, confidence: 'unknown', reason: null, windows: [] })
    expect(parseReading({ confidence: 'sure' }).confidence).toBe('unknown')
  })

  test('draws the five-hour and weekly windows with a tone from how full they are', () => {
    const chip = chipFor('claude', parseReading(claude), NOW)
    expect(chip.bars).toEqual([
      { name: '5h', value: '42%', pct: 42, tone: 'ok' },
      { name: 'week', value: '83%', pct: 83, tone: 'warn' },
    ])
    expect(chip.tone).toBe('warn')
    expect(chip.agent).toBe('Claude Code')
    expect(chip.title).toContain('Claude Code (max) usage')
    expect(chip.title).toContain('5 hours: 42% used, resets in 2 h 10 min')
    expect(chip.title).toContain('7 days: 83% used, resets in 3 d')
  })

  test('a full window is danger', () => {
    const chip = chipFor('claude', parseReading({ ...claude, windows: [{ label: '5 hours', kind: 'five_hour', used_percent: 97, resets_at: null }] }), NOW)
    expect(chip.tone).toBe('danger')
  })

  test('a window that reset after it was read says so instead of its old number', () => {
    const r = parseReading({ confidence: 'live', windows: [{ label: '5 hours', kind: 'five_hour', used_percent: 99, resets_at: '2026-12-18T07:00:00Z' }] })
    const chip = chipFor('claude', r, NOW)
    expect(chip.bars).toEqual([{ name: '5h', value: 'reset', pct: 0, tone: 'ok' }])
    expect(chip.tone).toBe('ok')
  })

  test('only two bars, and an unread allowance is unknown with its reason, never zero', () => {
    const many = { confidence: 'live', windows: [1, 2, 3].map((n) => ({ label: `pool ${n}`, kind: 'monthly', used_percent: n * 10 })) }
    expect(chipFor('agy', parseReading(many), NOW).bars.map((b) => b.value)).toEqual(['30%', '20%'])
    const unknown = chipFor('claude', parseReading({ confidence: 'unknown', reason: 'no Claude Code login found on this machine', windows: [] }), NOW)
    expect(unknown.bars).toEqual([])
    expect(unknown.tone).toBe('unknown')
    expect(unknown.title).toContain('no Claude Code login found')
  })

  test('spans read in a person’s words', () => {
    expect(spanText(20)).toBe('1 min')
    expect(spanText(40 * 60)).toBe('40 min')
    expect(spanText(3 * 3600)).toBe('3 h')
    expect(spanText(2 * 3600 + 10 * 60)).toBe('2 h 10 min')
    expect(spanText(3 * 86400)).toBe('3 d')
  })
})

describe('asking again', () => {
  const make = (answers: (() => unknown)[]) => {
    let clock = NOW
    let asked = 0
    const watch = new UsageWatch(
      async () => {
        const next = answers[Math.min(asked, answers.length - 1)]
        asked++
        return next()
      },
      (e) => String(e),
      () => clock,
    )
    return { watch, advance: (ms: number) => (clock += ms), asked: () => asked }
  }

  test('asks once, then waits until the answer is old', async () => {
    const t = make([() => claude])
    expect(await t.watch.refresh('claude')).toBe(true)
    expect(await t.watch.refresh('claude-code')).toBe(false)
    t.advance(FRESH_MS - 1)
    expect(await t.watch.refresh('claude')).toBe(false)
    t.advance(2)
    expect(await t.watch.refresh('claude')).toBe(true)
    expect(t.asked()).toBe(2)
  })

  test('never asks about an agent with no reader', async () => {
    const t = make([() => claude])
    expect(await t.watch.refresh('opencode')).toBe(false)
    expect(await t.watch.refresh(null)).toBe(false)
    expect(t.asked()).toBe(0)
  })

  test('a failed ask keeps the last windows as stale, then waits longer before trying again', async () => {
    const t = make([() => claude, () => Promise.reject(new Error('offline'))])
    await t.watch.refresh('claude')
    t.advance(FRESH_MS + 1)
    await t.watch.refresh('claude')
    const r = t.watch.current('claude')!
    expect(r.confidence).toBe('stale')
    expect(r.windows).toHaveLength(2)
    expect(r.reason).toContain('offline')
    t.advance(FRESH_MS + 1)
    expect(await t.watch.refresh('claude')).toBe(false)
    t.advance(RETRY_MS)
    expect(await t.watch.refresh('claude')).toBe(true)
  })

  test('a first failure is unknown, not zero', async () => {
    const t = make([() => Promise.reject(new Error('no host'))])
    await t.watch.refresh('codex')
    const r = t.watch.current('codex')!
    expect(r.confidence).toBe('unknown')
    expect(r.windows).toEqual([])
  })
})
