import { expect, test } from 'bun:test'
import { PERIOD_ADVERB, budgetChipLabel, pct, providerWindowChip, span, tightestWindow, usd, windowLabel, type BudgetsResponse, type ProvidersResponse } from './usageApi'

const budget = (name: string, p: number, state: 'ok' | 'warning' | 'exceeded') => ({
  name, scope: 'global', period: 'month' as const, action: 'block' as const, limit_usd: 20,
  spent_usd: (20 * p) / 100, pct: p, state, period_start: 0, resets_at: 1,
})
const resp = (...bs: ReturnType<typeof budget>[]): BudgetsResponse => ({
  budgets: bs, definitions: [], background_run_usd: null, allow_unpriced_models: [], problems: [],
})

test('money keeps tiny spend visible and dashes the unknown', () => {
  expect(usd(0.0042)).toBe('$0.0042')
  expect(usd(37.5)).toBe('$37.50')
  expect(usd(null)).toBe('-')
  expect(pct(84.6)).toBe('85%')
})

test('periods read as adverbs', () => {
  expect(PERIOD_ADVERB.day).toBe('daily')
  expect(PERIOD_ADVERB.month).toBe('monthly')
})

test('spans pick a readable unit', () => {
  expect(span(0.2)).toBe('<1h')
  expect(span(6)).toBe('6h')
  expect(span(72)).toBe('3 days')
  expect(span(24)).toBe('1 day')
})

test('the chip names the budget closest to its limit and stays quiet when all are fine', () => {
  expect(budgetChipLabel(resp(budget('a', 10, 'ok'), budget('b', 85, 'warning'), budget('c', 120, 'exceeded')))).toBe('This month 120%')
  expect(budgetChipLabel(resp(budget('a', 10, 'ok')))).toBeNull()
  expect(budgetChipLabel(undefined)).toBeNull()
})

test('allowance windows pick the tightest window for the chip and label all three windows', () => {
  expect(windowLabel('rolling')).toBe('5 hours')
  expect(windowLabel('weekly')).toBe('Week')
  expect(windowLabel('monthly')).toBe('Month')

  const windows = [
    { name: 'rolling', used_percent: 12, resets_at: '2026-12-16T18:00:00Z' },
    { name: 'weekly', used_percent: 84, resets_at: '2026-12-21T00:00:00Z' },
    { name: 'monthly', used_percent: 30, resets_at: '2027-01-01T00:00:00Z' },
  ]
  expect(tightestWindow(windows)?.name).toBe('weekly')

  const providers: ProvidersResponse = {
    generated_at: '2026-12-16T14:00:00Z',
    backends: [{
      backend: 'opencode-go',
      adapter: 'opencode_go',
      source: 'provider',
      status: 'ok',
      provider: { balance: null, spend: null, limit_remaining: null, windows },
      ledger: { today: 0, week: 0, month: 0, unpriced_calls: 0 },
      rate_limit: null,
      note: null,
    }],
  }
  expect(providerWindowChip(providers)).toEqual({
    label: 'OpenCode Go 16% left',
    title: 'OpenCode Go (Week): 84% used',
    warn: true,
  })
})
