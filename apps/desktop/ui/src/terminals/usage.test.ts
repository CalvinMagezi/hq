import { describe, expect, test } from 'bun:test'
import { UsageWatch, chipFor, parseReading, planText, readable, spanText, FRESH_MS, RETRY_MS } from './usage'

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
    expect(readable('opencode')).toBe('opencode')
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
    expect(chip.title).toContain('Claude Code (Max) usage')
    expect(chip.plan).toBe('Max')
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

  test('an agent with several pools shows its fullest five-hour and its fullest weekly window', () => {
    const agy = {
      confidence: 'live',
      windows: [
        { label: 'flash 5 hours', kind: 'five_hour', used_percent: 27 },
        { label: 'pro 5 hours', kind: 'five_hour', used_percent: 84 },
        { label: 'flash weekly', kind: 'weekly', used_percent: 10 },
        { label: 'pro weekly', kind: 'weekly', used_percent: 12 },
      ],
    }
    const chip = chipFor('agy', parseReading(agy), NOW)
    expect(chip.bars.map((b) => `${b.name} ${b.value}`)).toEqual(['5h 84%', 'week 12%'])
  })

  test('a plan with three windows shows the five-hour and weekly ones, and the month is in the hover', () => {
    const go = {
      account: 'go',
      confidence: 'live',
      windows: [
        { label: 'Month', kind: 'monthly', used_percent: 60 },
        { label: '5 hours', kind: 'five_hour', used_percent: 1 },
        { label: 'Week', kind: 'weekly', used_percent: 5 },
      ],
    }
    const chip = chipFor('opencode', parseReading(go), NOW)
    expect(chip.bars.map((b) => b.name)).toEqual(['5h', 'week'])
    expect(chip.title).toContain('Month: 60% used')
    expect(chip.plan).toBe('Go')
  })

  test('the plan is the login’s own label; Copilot’s account is a login name and is not shown as a plan', () => {
    expect(planText('codex', 'plus')).toBe('Plus')
    expect(planText('claude', 'pro_lite')).toBe('Pro lite')
    expect(planText('copilot', 'some-login')).toBeNull()
    expect(planText('claude', null)).toBeNull()
  })

  test('a plan with no usage figure says so beside the plan, and a failure keeps its reason for the hover', () => {
    const cursor = chipFor('cursor', parseReading({ account: 'Pro', confidence: 'unknown', reason: 'Cursor shows no usage figure in its CLI; check the vendor dashboard', windows: [] }), NOW)
    expect(cursor.plan).toBe('Pro')
    expect(cursor.note).toBe('no usage figure')
    const failed = chipFor('claude', parseReading({ confidence: 'unknown', reason: '`claude` was not found in the folders this host searches', windows: [] }), NOW)
    expect(failed.note).toBe('usage not read')
    expect(failed.title).toContain('was not found in the folders this host searches')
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
    expect(await t.watch.refresh('gemini')).toBe(false)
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
