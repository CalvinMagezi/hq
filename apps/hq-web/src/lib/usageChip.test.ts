import { expect, test } from 'bun:test'
import type { CopilotUsage } from './copilotUsageApi'
import type { HqSettings } from './settingsApi'
import type { ProviderRow, ProvidersResponse } from './usageApi'
import { chainOf, providerName, serviceChips } from './usageChip'

const ledger = { today: 0, week: 0, month: 0, unpriced_calls: 0 }

function row(backend: string, over: Partial<ProviderRow> = {}): ProviderRow {
  return { backend, adapter: 'x', source: 'ledger', status: 'ledger_only', provider: null, ledger, rate_limit: null, note: null, ...over }
}

function providers(...backends: ProviderRow[]): ProvidersResponse {
  return { generated_at: '2026-12-17T06:00:00Z', backends }
}

function entry(name: string, host: string, over: Record<string, unknown> = {}) {
  return { name, kind: 'openai_compatible', model: 'm', effort: null, endpoint_host: host, primary: false, fallback_position: null, ...over }
}

function settings(...entries: ReturnType<typeof entry>[]): HqSettings {
  return {
    model: { active: 'deepseek-v4.1-flash', default_model: 'x', relay_override: null, local_only: false },
    backends: { configured: true, primary: entries.find((e) => e.primary)?.name ?? '', fallbacks: [], entries },
  } as unknown as HqSettings
}

const copilot: CopilotUsage = {
  active: true,
  quota: { login: null, plan: null, sku: null, entitlement: 30000, credits_used: 14800, remaining: 15200, percent_remaining: 50, overage_permitted: false, reset_at: null, fetched_at: '' },
  burn: { windows: [], projected_at_reset: null, hours_to_reset: null, projected_exhaustion_at: null, exhausts_before_reset: false, overage_permitted: false, sample_count: 3, confidence: 'low' },
}

const opencode = row('opencode-go', {
  source: 'provider',
  status: 'ok',
  provider: { balance: null, spend: null, limit_remaining: null, windows: [{ name: 'weekly', used_percent: 42.4 }] },
})

const both = settings(
  entry('opencode-go', 'opencode.ai', { primary: true }),
  entry('copilot', 'api.githubcopilot.com', { fallback_position: 0, kind: 'github_copilot' }),
)

test('names a service from its host and kind', () => {
  expect(providerName('opencode.ai', 'openai_compatible')).toBe('OpenCode Go')
  expect(providerName('api.githubcopilot.com:443', null)).toBe('GitHub Copilot')
  expect(providerName('localhost:11434', null)).toBe('This computer')
  expect(providerName(null, null, 'mine')).toBe('Mine')
})

test('the chip follows the service HQ tries first, not whichever balance is metered', () => {
  const chips = serviceChips({ settings: both, providers: providers(opencode, row('copilot')), copilot })
  expect(chips[0]?.label).toBe('OpenCode Go 42%')
  expect(chips[0]?.warn).toBe(false)
  expect(chips[1]?.label).toBe('Copilot 15.2k left')
})

test('Copilot first in the order still shows the Copilot balance', () => {
  const copilotFirst = settings(
    entry('copilot', 'api.githubcopilot.com', { primary: true, kind: 'github_copilot' }),
    entry('opencode-go', 'opencode.ai', { fallback_position: 0 }),
  )
  expect(serviceChips({ settings: copilotFirst, providers: providers(opencode, row('copilot')), copilot })[0]?.label).toBe('Copilot 15.2k left')
})

test('a metered Copilot plan shows after the listed services when the order omits it', () => {
  const only = settings(entry('opencode-go', 'opencode.ai', { primary: true }))
  const chips = serviceChips({ settings: only, providers: providers(opencode), copilot })
  expect(chips.map((c) => c.label)).toEqual(['OpenCode Go 42%', 'Copilot 15.2k left'])
})

test('a service with no usage data yields no chip, and the next one speaks under its own name', () => {
  const chips = serviceChips({ settings: both, providers: providers(row('opencode-go'), row('copilot')), copilot })
  expect(chips.map((c) => c.label)).toEqual(['Copilot 15.2k left'])
  expect(serviceChips({ settings: both, providers: providers(row('opencode-go'), row('copilot')) })).toEqual([])
})

test('a balance or key cap reads as what is left, an exhausted window warns', () => {
  const balance = row('deepseek', { source: 'provider', status: 'ok', provider: { balance: { amount: 4.2, currency: 'USD' }, spend: null, limit_remaining: null } })
  const s = settings(entry('deepseek', 'api.deepseek.com', { primary: true }))
  expect(serviceChips({ settings: s, providers: providers(balance) })[0]?.label).toBe('DeepSeek $4.20 left')
  const full = row('opencode-go', { status: 'empty', provider: { balance: null, spend: null, limit_remaining: null, windows: [{ name: 'rolling', used_percent: 100, rate_limited: true }] } })
  expect(serviceChips({ settings: both, providers: providers(full) })[0]?.warn).toBe(true)
})

test('today\'s own record is the last resort', () => {
  const spent = row('opencode-go', { ledger: { ...ledger, today: 0.5 } })
  expect(serviceChips({ settings: both, providers: providers(spent) })[0]?.label).toBe('OpenCode Go $0.50 today')
})

test('with no order set, Copilot then every listed service', () => {
  const none = { backends: { configured: false, primary: '', fallbacks: [], entries: [] } } as unknown as HqSettings
  expect(chainOf(none, undefined)).toEqual([])
  expect(serviceChips({ settings: none, providers: providers(opencode), copilot }).map((c) => c.label)).toEqual(['Copilot 15.2k left', 'OpenCode Go 42%'])
})

test('a backend that is switched off is skipped', () => {
  const off = settings(entry('opencode-go', 'opencode.ai', { primary: true, enabled: false }), entry('copilot', 'api.githubcopilot.com', { fallback_position: 0 }))
  expect(chainOf(off, undefined).map((r) => r.backend)).toEqual(['copilot'])
})
