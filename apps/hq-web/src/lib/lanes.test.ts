import { expect, test } from 'bun:test'
import type { HarnessSession } from '~/lib/sessionsApi'
import { inLane, laneOfHarness, laneRows, nextStep, spanOf, type LaneReading, type LaneReport } from './lanes'

const NOW = Date.parse('2026-12-17T20:00:00Z')

const win = (over: Record<string, unknown> = {}) => ({ label: 'the week', used_percent: 40, warn: false, block: false, expired: false, resets_at: '2026-12-17T23:00:00Z', ...over })
const reading = (lane: string, over: Partial<LaneReading> = {}): LaneReading => ({ host: 'native', lane, windows: [win()], confidence: 'live', age_seconds: 30, ...over }) as LaneReading
const report = (...lanes: LaneReading[]): LaneReport => ({ enabled: true, hosts: [], lanes })
const session = (harness: string, over: Record<string, unknown> = {}) =>
  ({ id: `hs-${Math.random()}`, harness, host: 'native', cwd: '/w', status: 'running', agent_status: 'working', archived: false, created_at: '2026-12-17 10:00:00', ...over }) as unknown as HarnessSession

test('a helper kind maps to the lane the server meters it under', () => {
  expect(laneOfHarness('claude-code')).toBe('claude')
  expect(laneOfHarness('github-copilot')).toBe('copilot')
  expect(laneOfHarness('antigravity')).toBe('agy')
  expect(laneOfHarness('opencode')).toBe('opencode')
})

test('what is left is the tightest window that has not reset, with its reset time', () => {
  const r = report(reading('codex', { windows: [win({ label: '5 hours', used_percent: 20 }), win({ used_percent: 62 }), win({ label: 'old', used_percent: 99, expired: true })] as never }))
  const { rows } = laneRows(r, [], NOW)
  expect(rows[0].line).toBe('38% left of the week · resets in 3 h')
  expect(rows[0].tone).toBe('ok')
})

test('block and warn flags come from the server, and a pace warning shows without a flag', () => {
  const r = report(
    reading('claude', { windows: [win({ used_percent: 97, block: true, warn: true })] as never }),
    reading('codex', { windows: [win({ used_percent: 50, pace: { projected_percent: 120, status: 'over_pace' } })] as never }),
  )
  const { rows } = laneRows(r, [], NOW)
  expect(rows.find((x) => x.lane === 'claude')?.tone).toBe('danger')
  const codex = rows.find((x) => x.lane === 'codex')
  expect(codex?.tone).toBe('warn')
  expect(codex?.note).toContain('120%')
})

test('an unreadable allowance is never shown as zero, and a quiet unreadable lane is left to one line', () => {
  const r = report(reading('opencode', { windows: [], confidence: 'unknown', reason: 'not signed in' }), reading('cursor', { windows: [], confidence: 'unknown' }))
  const { rows, quiet } = laneRows(r, [session('opencode')], NOW)
  expect(rows).toHaveLength(1)
  expect(rows[0].name).toBe('OpenCode')
  expect(rows[0].line).toBe("Allowance can't be read")
  expect(rows[0].note).toBe('not signed in')
  expect(rows[0].running).toBe(1)
  expect(quiet).toEqual(['Cursor'])
  expect(JSON.stringify(rows)).not.toContain('0% left')
})

test('a stale reading says how old it is', () => {
  const { rows } = laneRows(report(reading('codex', { confidence: 'stale', age_seconds: 7200 })), [], NOW)
  expect(rows[0].note).toBe('last read 2 h ago')
})

test('lanes with people waiting come first, and counts ignore archived, offline and ended helpers', () => {
  const blocked = { agent_status: 'blocked' }
  const sessions = [
    session('codex'),
    session('claude-code', blocked),
    session('claude-code', blocked),
    session('codex', { archived: true }),
    session('codex', { status: 'exited' }),
    session('codex', { reachable: false }),
  ]
  const { rows } = laneRows(report(reading('codex'), reading('claude')), sessions, NOW)
  expect(rows.map((r) => [r.lane, r.running, r.needs])).toEqual([['claude', 2, 2], ['codex', 1, 0]])
  expect(nextStep(rows)).toEqual({ kind: 'needs', count: 2 })
})

test('with nobody waiting, a lane at its block line is the next thing, then all clear', () => {
  const low = laneRows(report(reading('claude', { windows: [win({ used_percent: 99, block: true })] as never })), [], NOW).rows
  expect(nextStep(low)).toEqual({ kind: 'low', names: ['Claude Code'] })
  expect(nextStep(laneRows(report(reading('codex')), [session('codex')], NOW).rows)).toEqual({ kind: 'clear' })
  expect(nextStep([])).toBeNull()
})

test('a sampler that is off still lists the lanes helpers run on', () => {
  const { rows } = laneRows({ enabled: false, hosts: [], lanes: [reading('codex')] }, [session('codex')], NOW)
  expect(rows).toHaveLength(1)
  expect(rows[0].tone).toBe('unknown')
  expect(rows[0].running).toBe(1)
})

test('spans read in minutes, hours and days', () => {
  expect(spanOf(30)).toBe('1 min')
  expect(spanOf(3 * 3600)).toBe('3 h')
  expect(spanOf(3 * 86400)).toBe('3 d')
})

test('picking a lane narrows the list to the helpers on it, and none picked leaves it whole', () => {
  const list = [session('claude-code'), session('codex'), session('github-copilot'), session('codex')]
  expect(inLane(list, null)).toHaveLength(4)
  expect(inLane(list, 'codex')).toHaveLength(2)
  expect(inLane(list, 'claude').map((s) => s.harness)).toEqual(['claude-code'])
  expect(inLane(list, 'copilot')).toHaveLength(1)
})

test('an ended helper shows what it said and what it was unsure about; a running one does not', async () => {
  const { finishLines } = await import('./helperView')
  const report = { summary: 'Split the parser.\n\nAdded tests.', artifacts: [], unsure: ['Kept the old name', ' '] }
  const ended = finishLines({ status: 'exited', done_report: report })
  expect(ended.said).toBe('It said: Split the parser. Added tests.')
  expect(ended.unsure).toBe('Unsure about: Kept the old name')
  expect(finishLines({ status: 'running', done_report: report })).toEqual({ said: null, unsure: null })
  expect(finishLines({ status: 'exited', done_report: null })).toEqual({ said: null, unsure: null })
  const long = finishLines({ status: 'stopped', done_report: { summary: 'x'.repeat(400), artifacts: [] } })
  expect(long.said?.endsWith('...')).toBe(true)
  expect(long.said?.length).toBeLessThan(190)
  expect(long.unsure).toBeNull()
})
