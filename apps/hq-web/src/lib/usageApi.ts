import { queryOptions } from '@tanstack/react-query'
import { hqJson } from './hqAuth'
import { formatCompact } from './copilotUsageApi'
import { limitChip, serviceName } from './spendLimits'
import { t, type StringKey } from '~/strings'

export type BudgetState = 'ok' | 'warning' | 'exceeded'
export type BudgetPeriod = 'day' | 'week' | 'month'
export type BudgetAction = 'block' | 'downgrade' | 'notify'
export type Confidence = 'low' | 'medium' | 'high'

export interface BudgetStatus {
  name: string
  scope: string
  period: BudgetPeriod
  action: BudgetAction
  limit_usd: number
  spent_usd: number
  pct: number
  state: BudgetState
  period_start: number
  resets_at: number
}

export interface BudgetDef {
  name: string
  scope: string
  period: BudgetPeriod
  limit_usd: number
  soft_pct: number[]
  action: BudgetAction
  downgrade_model?: string | null
}

export interface BudgetsResponse {
  budgets: BudgetStatus[]
  /** The budgets as configured, so an edit keeps fields the status does not carry. */
  definitions: BudgetDef[]
  background_run_usd: number | null
  allow_unpriced_models: string[]
  problems: string[]
}

export interface ForecastWindow {
  window_hours: number
  usd: number
  per_hour: number
}

export interface Forecast {
  windows: ForecastWindow[]
  rate_per_hour: number | null
  spent_this_period: number
  hours_to_reset: number
  projected_period_total: number | null
  limit_usd: number | null
  hours_to_limit: number | null
  projected_exhaustion_at: string | null
  exhausts_before_reset: boolean
  confidence: Confidence
  history_hours: number
  seasonality_note: string | null
}

export interface Driver {
  name: string
  usd: number
  calls: number
  avg_input_tokens: number
  cache_hit_rate: number | null
}

export interface ForecastResponse {
  month: Forecast
  budgets: { budget: string; scope: string; forecast: Forecast }[]
  drivers: { models: Driver[]; origins: Driver[] }
}

export interface LedgerWindows {
  today: number
  week: number
  month: number
  unpriced_calls: number
}

export interface UsageWindow {
  name: string
  used_percent: number
  resets_at?: string | null
  rate_limited?: boolean
}

export interface ProviderReading {
  balance: { amount: number; currency: string } | null
  spend: { today: number | null; week: number | null; month: number | null } | null
  limit_remaining: number | null
  windows?: UsageWindow[]
}

export interface RateLimitReading {
  requests_limit: number | null
  requests_remaining: number | null
  requests_reset: string | null
  tokens_limit: number | null
  tokens_remaining: number | null
  tokens_reset: string | null
  captured_at: number
}

export interface ProviderRow {
  backend: string
  adapter: string
  source: 'provider' | 'ledger'
  status: 'ok' | 'empty' | 'refused' | 'error' | 'no_key' | 'local' | 'subscription' | 'ledger_only'
  provider: ProviderReading | null
  ledger: LedgerWindows
  rate_limit: RateLimitReading | null
  note: string | null
  /** "chatgpt" for the owner's ChatGPT plan, which tells apps nothing about what is left. */
  plan?: string | null
  /** Tokens HQ used on this backend; absent on an older HQ. */
  tokens?: { today: number; week: number }
}

/** Where the owner reads what is left on their ChatGPT plan. */
export const CHATGPT_USAGE_URL = 'https://chatgpt.com/settings/usage'

/** The header's words for the ChatGPT plan: what HQ used today, or that the limit is reached. Null for any other row. */
export function planChip(r: ProvidersResponse | undefined, backend: string): { label: string; title: string; warn: boolean } | null {
  const row = r?.backends.find((b) => b.backend === backend)
  if (row?.plan !== 'chatgpt') return null
  const service = serviceName(row.backend)
  if (row.status === 'empty') {
    const label = t('usage_line_limit', { provider: service })
    return { label, title: label, warn: true }
  }
  const amount = formatCompact(row.tokens?.today ?? 0)
  return { label: t('usage_chip_plan', { provider: service, amount }), title: t('usage_line_plan', { provider: service, amount }), warn: false }
}

/** What one model used in the last 30 days. `input_tokens` includes what came from the cache. */
export interface ModelTotal {
  model: string
  calls: number
  input_tokens: number
  output_tokens: number
  cache_read_tokens: number
  /** Tokens stored in the provider's cache; absent on an older HQ. */
  cache_write_tokens?: number
}

export interface ProvidersResponse {
  generated_at: string
  backends: ProviderRow[]
  /** Absent on an HQ that predates the per-model totals. */
  models?: ModelTotal[]
}

export const budgetsQuery = queryOptions({
  queryKey: ['usage-budgets'],
  queryFn: (): Promise<BudgetsResponse> => hqJson('/api/budgets'),
})

export const forecastQuery = queryOptions({
  queryKey: ['usage-forecast'],
  queryFn: (): Promise<ForecastResponse> => hqJson('/api/usage/forecast'),
})

export const providersQuery = queryOptions({
  queryKey: ['usage-providers'],
  queryFn: (): Promise<ProvidersResponse> => hqJson('/api/usage/providers'),
})

export function saveBudgets(defs: BudgetDef[], rest: Pick<BudgetsResponse, 'background_run_usd' | 'allow_unpriced_models'>) {
  return hqJson<{ saved: number }>('/api/budgets', 'PUT', {
    budgets: defs,
    background_run_usd: rest.background_run_usd,
    allow_unpriced_models: rest.allow_unpriced_models,
  })
}

const SMALL_USD = 10

export function usd(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return '-'
  if (n !== 0 && Math.abs(n) < 0.01) return `$${n.toFixed(4)}`
  return `$${n.toFixed(Math.abs(n) < SMALL_USD ? 3 : 2).replace(/(\.\d\d)0$/, '$1')}`
}

export function pct(n: number | null | undefined): string {
  return n === null || n === undefined || !Number.isFinite(n) ? '-' : `${Math.round(n)}%`
}

const HOURS_PER_DAY = 24

export const PERIOD_ADVERB: Record<BudgetPeriod, string> = { day: 'daily', week: 'weekly', month: 'monthly' }

/** A span of hours as the largest sensible unit: "6h", "3 days". */
export function span(hours: number | null | undefined): string {
  if (hours === null || hours === undefined || !Number.isFinite(hours)) return '-'
  if (hours < 1) return '<1h'
  if (hours < HOURS_PER_DAY) return `${Math.round(hours)}h`
  const days = Math.round(hours / HOURS_PER_DAY)
  return `${days} day${days === 1 ? '' : 's'}`
}

/** The budget closest to its limit that needs attention, as a header chip label. */
export function budgetChipLabel(r: BudgetsResponse | undefined): string | null {
  const worst = [...(r?.budgets ?? [])]
    .filter((b) => b.state !== 'ok')
    .sort((a, b) => b.pct - a.pct)[0]
  return worst ? limitChip(worst) : null
}

const CHIP_TITLE: Record<BudgetPeriod, StringKey> = {
  day: 'usage_chip_title_day',
  week: 'usage_chip_title_week',
  month: 'usage_chip_title_month',
}

export function budgetChipTitle(r: BudgetsResponse | undefined): string {
  const worst = [...(r?.budgets ?? [])].filter((b) => b.state !== 'ok').sort((a, b) => b.pct - a.pct)[0]
  return worst ? t(CHIP_TITLE[worst.period], { spent: usd(worst.spent_usd), limit: usd(worst.limit_usd), pct: pct(worst.pct) }) : t('row_spending')
}

const WINDOW_LABELS: Record<string, StringKey> = {
  rolling: 'usage_window_rolling',
  weekly: 'usage_window_weekly',
  monthly: 'usage_window_monthly',
}

export function windowLabel(name: string): string {
  const key = WINDOW_LABELS[name.toLowerCase()]
  return key ? t(key) : name
}

/** Pick the tightest allowance window: a rate-limited window first, then highest percent used. */
export function tightestWindow(windows: UsageWindow[] | undefined): UsageWindow | null {
  if (!windows || windows.length === 0) return null
  return [...windows].sort((a, b) => {
    const aLim = a.rate_limited ? 1 : 0
    const bLim = b.rate_limited ? 1 : 0
    if (aLim !== bLim) return bLim - aLim
    return b.used_percent - a.used_percent
  })[0] ?? null
}

/** Tightest allowance-window chip across providers (e.g. OpenCode Go). */
export function providerWindowChip(
  r: ProvidersResponse | undefined,
  backend?: string,
): { label: string; title: string; warn: boolean } | null {
  for (const row of r?.backends ?? []) {
    if (backend !== undefined && row.backend !== backend) continue
    const w = tightestWindow(row.provider?.windows)
    if (!w) continue
    const service = serviceName(row.backend)
    const used = pct(w.used_percent)
    return {
      label: t('usage_window_chip_left', { service, pct: pct(100 - w.used_percent) }),
      title: t('usage_window_chip_title', {
        service,
        window: windowLabel(w.name),
        pct: used,
      }),
      warn: Boolean(w.rate_limited) || w.used_percent >= 80,
    }
  }
  return null
}
