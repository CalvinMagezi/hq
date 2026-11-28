import { expect, test } from 'bun:test'
import {
  chipLabel,
  formatCompact,
  formatPerHour,
  type CopilotBurn,
  type CopilotUsage,
} from './copilotUsageApi'

const burn = (over: Partial<CopilotBurn> = {}): CopilotBurn => ({
  windows: [],
  projected_at_reset: 45000,
  hours_to_reset: 20,
  projected_exhaustion_at: null,
  exhausts_before_reset: false,
  overage_permitted: false,
  sample_count: 10,
  confidence: 'high',
  ...over,
})

test('formatCompact shortens thousands and millions', () => {
  expect(formatCompact(12940)).toBe('12.9k')
  expect(formatCompact(950)).toBe('950')
  expect(formatCompact(50000)).toBe('50k')
  expect(formatCompact(1_250_000)).toBe('1.3M')
})

test('formatPerHour handles unknowns and units', () => {
  expect(formatPerHour(null)).toBe('-')
  expect(formatPerHour(1200)).toBe('1.2k/h')
})

test('chipLabel shows only for a metered active account', () => {
  const usage: CopilotUsage = {
    active: true,
    burn: burn(),
    quota: {
      login: null, plan: null, sku: null, entitlement: 50000, credits_used: 37009, remaining: 12940,
      percent_remaining: 25.8, overage_permitted: true, reset_at: null, fetched_at: '2026-09-30T00:00:00Z',
    },
  }
  expect(chipLabel(usage)).toBe('12.9k left')
  expect(chipLabel({ active: false })).toBeNull()
  expect(chipLabel({ active: true, note: 'free' })).toBeNull()
  expect(chipLabel(undefined)).toBeNull()
})
