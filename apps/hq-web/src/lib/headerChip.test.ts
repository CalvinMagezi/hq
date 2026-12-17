import { expect, test } from 'bun:test'
import { headerChip } from './headerChip'
import type { CopilotUsage } from './copilotUsageApi'
import type { ProvidersResponse } from './usageApi'

const copilot: CopilotUsage = {
  active: true,
  quota: { login: null, plan: null, sku: null, entitlement: 30000, credits_used: 14800, remaining: 15200, percent_remaining: 50, overage_permitted: false, reset_at: null, fetched_at: '2026-12-17T00:00:00Z' },
  burn: { windows: [], projected_at_reset: null, hours_to_reset: null, projected_exhaustion_at: null, exhausts_before_reset: false, overage_permitted: false, sample_count: 3, confidence: 'low' },
}
const providers: ProvidersResponse = {
  generated_at: '2026-12-17T00:00:00Z',
  backends: [
    {
      backend: 'opencode-go', adapter: 'opencode_go', source: 'provider', status: 'ok',
      provider: { balance: null, spend: null, limit_remaining: null, windows: [{ name: 'rolling', used_percent: 12 }, { name: 'weekly', used_percent: 40 }] },
      ledger: { today: 0, week: 0, month: 0, unpriced_calls: 0 }, rate_limit: null, note: null,
    },
  ],
}
const entry = (name: string, kind: string, host: string, primary: boolean, fallback: number | null) => ({
  name, kind, model: null, effort: null, endpoint_host: host, primary, fallback_position: fallback,
})
const settings = (...entries: ReturnType<typeof entry>[]) => ({ backends: { configured: true, primary: '', fallbacks: [], entries } })

test('the pill follows the service that answers first, not Copilot by default', () => {
  const chip = headerChip({
    copilot, providers,
    settings: settings(entry('opencode-go', 'opencode_go', 'opencode.ai', true, null), entry('copilot', 'github_copilot_api', 'api.githubcopilot.com', false, 0)),
  })
  expect(chip.label).toBe('OpenCode Go 60% left')
  expect(chip.title).toContain('used')
})

test('Copilot first in the order still shows its credits', () => {
  const chip = headerChip({
    copilot, providers,
    settings: settings(entry('copilot', 'github_copilot_api', 'api.githubcopilot.com', true, null), entry('opencode-go', 'opencode_go', 'opencode.ai', false, 0)),
  })
  expect(chip.label).toBe('15.2k left')
})

test('a service with nothing to show hands over to the next in the order', () => {
  const chip = headerChip({
    copilot: { active: false }, providers,
    settings: settings(entry('copilot', 'github_copilot_api', 'api.githubcopilot.com', true, null), entry('opencode-go', 'opencode_go', 'opencode.ai', false, 0)),
  })
  expect(chip.label).toBe('OpenCode Go 60% left')
})

test('with no order known the old order holds', () => {
  expect(headerChip({ copilot, providers }).label).toBe('15.2k left')
  expect(headerChip({ providers }).label).toBe('OpenCode Go 60% left')
  expect(headerChip({}).label).toBeNull()
})

test('a tight allowance window warns', () => {
  const tight = structuredClone(providers)
  tight.backends[0].provider!.windows = [{ name: 'weekly', used_percent: 90 }]
  const chip = headerChip({ providers: tight, settings: settings(entry('opencode-go', 'opencode_go', 'opencode.ai', true, null)) })
  expect(chip.limit).toBe(true)
})
