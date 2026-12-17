// The header balance chip: one candidate per AI service, in the order HQ tries them, so the chip
// speaks about the service that is answering. The phone does the same (`UsageWords.serviceChips`).
// A service that reports nothing yields no candidate and the next one is tried; with nothing at all
// the chip stays hidden.

import { t } from '~/strings'
import { serviceName } from './spendLimits'
import { chipLabel, chipTitle, type CopilotUsage } from './copilotUsageApi'
import { openrouterChipLabel, openrouterChipTitle, type OpenRouterUsageResponse } from './openrouterUsageApi'
import type { HqSettings } from './settingsApi'
import { tightestWindow, usd, windowLabel, type ProviderReading, type ProviderRow, type ProvidersResponse } from './usageApi'

export const COPILOT = 'GitHub Copilot'
const OPENROUTER = 'OpenRouter'
const WARN_PERCENT = 80

export interface ChipView {
  label: string
  title: string
  /** Amber: close to or past what the service allows. */
  warn: boolean
}

export interface ChainRow {
  backend: string
  provider: string
}

const LOCAL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]', '0.0.0.0'])

/** Whose service a backend is, from the host it talks to; the kind says it where the host is not enough. */
export function providerName(host: string | null | undefined, kind: string | null | undefined, backend = ''): string {
  const raw = (host ?? '').toLowerCase()
  const h = raw.startsWith('[') ? `${raw.split(']')[0]}]` : raw.split(':')[0]
  const k = (kind ?? '').toLowerCase()
  if (h.includes('githubcopilot.com') || k.includes('copilot')) return COPILOT
  if (h.includes('openrouter') || k.includes('openrouter')) return OPENROUTER
  if (h === 'api.deepseek.com') return 'DeepSeek'
  if (h === 'api.anthropic.com' || (k.includes('anthropic') && !h)) return 'Anthropic'
  if (h.includes('googleapis.com')) return 'Google AI'
  if (h === 'api.openai.com') return 'OpenAI'
  if (h === 'api.groq.com') return 'Groq'
  if (h.includes('cerebras')) return 'Cerebras'
  if (h.includes('moonshot')) return 'Moonshot'
  if (h.includes('kimi') || k.includes('kimi')) return 'Kimi Code'
  if (h.includes('opencode.ai') || k.includes('opencode')) return 'OpenCode Go'
  if (LOCAL_HOSTS.has(h)) return 'This computer'
  if (h) return h.replace(/^api\./, '')
  return backend ? backend.charAt(0).toUpperCase() + backend.slice(1) : 'Not set'
}

/**
 * The AI services in the order HQ tries them, from `backends.entries` of /api/settings. Empty when
 * no order is configured. A backend that is switched off is left out, as is one the providers
 * route does not list when it lists any.
 */
export function chainOf(settings: HqSettings | undefined, providers: ProvidersResponse | undefined): ChainRow[] {
  const b = settings?.backends
  if (!b?.configured) return []
  const listed = new Set((providers?.backends ?? []).map((r) => r.backend))
  const rows: (ChainRow & { position: number })[] = []
  for (const e of b.entries) {
    if (e.enabled === false) continue
    if (listed.size > 0 && !listed.has(e.name)) continue
    const position = e.primary ? 1 : e.fallback_position !== null && e.fallback_position !== undefined ? e.fallback_position + 2 : null
    if (position === null) continue
    rows.push({ backend: e.name, provider: providerName(e.endpoint_host, e.kind, e.name), position })
  }
  return rows.sort((a, b2) => a.position - b2.position).map(({ backend, provider }) => ({ backend, provider }))
}

/** What is left on a key with a spend cap or on the account's balance, as the provider says it. */
function leftText(r: ProviderReading | null | undefined): string | null {
  if (!r) return null
  if (r.limit_remaining !== null && r.limit_remaining !== undefined) return usd(r.limit_remaining)
  const b = r.balance
  if (!b) return null
  return !b.currency || b.currency.toUpperCase() === 'USD' ? usd(b.amount) : `${b.amount.toFixed(2)} ${b.currency.toUpperCase()}`
}

function todayAmount(row: ProviderRow): number | null {
  const fromProvider = row.provider?.spend?.today
  if (fromProvider !== null && fromProvider !== undefined) return fromProvider
  return row.ledger.today > 0 ? row.ledger.today : null
}

/** What is left on a service that has a balance or a cap, else its tightest allowance window, else what it cost today. */
export function rowChip(service: string, row: ProviderRow | undefined): ChipView | null {
  if (!row) return null
  const left = leftText(row.provider)
  if (left) {
    return { label: t('usage_line_left', { provider: service, amount: left }), title: `${service}: ${left} left`, warn: row.status === 'empty' }
  }
  const w = tightestWindow(row.provider?.windows)
  if (w) {
    const pct = `${Math.round(w.used_percent)}%`
    return {
      label: t('usage_window_chip', { service, pct }),
      title: t('usage_window_chip_title', { service, window: windowLabel(w.name), pct }),
      warn: Boolean(w.rate_limited) || w.used_percent >= WARN_PERCENT,
    }
  }
  const today = todayAmount(row)
  if (today !== null) {
    return { label: t('usage_line_today', { provider: service, amount: usd(today) }), title: `${service}: ${usd(today)} today`, warn: false }
  }
  return null
}

function copilotChip(copilot: CopilotUsage | undefined): ChipView | null {
  const left = chipLabel(copilot)?.replace(/ left$/, '')
  // Named, so it is never mistaken for the balance of a service that is answering instead.
  return left ? { label: t('usage_line_left', { provider: 'Copilot', amount: left }), title: chipTitle(copilot), warn: false } : null
}

function openrouterChip(openrouter: OpenRouterUsageResponse | undefined): ChipView | null {
  const label = openrouterChipLabel(openrouter)
  return label ? { label, title: openrouterChipTitle(openrouter), warn: false } : null
}

export interface ChipInputs {
  settings?: HqSettings
  providers?: ProvidersResponse
  copilot?: CopilotUsage
  openrouter?: OpenRouterUsageResponse
}

function rowFor(providers: ProvidersResponse | undefined, backend: string): ProviderRow | undefined {
  return providers?.backends.find((r) => r.backend === backend)
}

/** One chip candidate per service, the one that answers first up front. */
export function serviceChips({ settings, providers, copilot, openrouter }: ChipInputs): ChipView[] {
  const chain = chainOf(settings, providers)
  const out: (ChipView | null)[] = []
  if (chain.length === 0) {
    out.push(copilotChip(copilot), openrouterChip(openrouter))
    for (const r of providers?.backends ?? []) out.push(rowChip(serviceName(r.backend), r))
    return out.filter((c): c is ChipView => c !== null)
  }
  const seen = new Set<string>()
  for (const row of chain) {
    if (seen.has(row.provider)) continue
    seen.add(row.provider)
    if (row.provider === COPILOT) out.push(copilotChip(copilot))
    else if (row.provider === OPENROUTER) out.push(openrouterChip(openrouter) ?? rowChip(row.provider, rowFor(providers, row.backend)))
    else out.push(rowChip(row.provider, rowFor(providers, row.backend)))
  }
  // A metered Copilot plan shows even when the order does not list it, as on the phone.
  if (!seen.has(COPILOT)) out.push(copilotChip(copilot))
  return out.filter((c): c is ChipView => c !== null)
}
