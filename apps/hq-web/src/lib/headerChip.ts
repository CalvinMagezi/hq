import { chipLabel, chipTitle, type CopilotUsage } from './copilotUsageApi'
import { openrouterChipLabel, openrouterChipTitle, type OpenRouterUsageResponse } from './openrouterUsageApi'
import type { HqSettings } from './settingsApi'
import { budgetChipLabel, budgetChipTitle, planChip, providerWindowChip, type BudgetsResponse, type ProvidersResponse } from './usageApi'

export interface HeaderChip {
  label: string | null
  title: string
  limit: boolean
}

export interface HeaderChipInput {
  budgets?: BudgetsResponse
  copilot?: CopilotUsage
  openrouter?: OpenRouterUsageResponse
  providers?: ProvidersResponse
  settings?: Pick<HqSettings, 'backends'>
}

type Service = 'chatgpt' | 'copilot' | 'openrouter' | 'other'

/** Which service a backend entry talks to, read the way the phone reads it. */
function serviceOf(entry: { kind: string | null; endpoint_host: string | null }): Service {
  const host = (entry.endpoint_host ?? '').toLowerCase()
  const kind = (entry.kind ?? '').toLowerCase()
  if (host.includes('githubcopilot.com') || kind.includes('copilot')) return 'copilot'
  if (kind.includes('chatgpt')) return 'chatgpt'
  if (host.includes('openrouter') || kind.includes('openrouter')) return 'openrouter'
  return 'other'
}

/** The backends in the order HQ tries them: the primary, then the fallbacks. Empty when the order is not known. */
function chainOf(settings: HeaderChipInput['settings']): { name: string; service: Service }[] {
  const b = settings?.backends
  if (!b?.configured) return []
  return b.entries
    .map((e) => ({ e, at: e.primary ? 0 : e.fallback_position === null ? null : e.fallback_position + 1 }))
    .filter((x): x is { e: typeof x.e; at: number } => x.at !== null)
    .sort((a, b2) => a.at - b2.at)
    .map(({ e }) => ({ name: e.name, service: serviceOf(e) }))
}

/**
 * The balance or limit chip. A budget near its limit comes first, because it is what will block a call. Then the balance of the
 * service that answers first, so the pill follows the model in use. With no order known, Copilot, OpenRouter, then an allowance
 * window, as before.
 */
export function headerChip(i: HeaderChipInput): HeaderChip {
  const budget = budgetChipLabel(i.budgets)
  if (budget) return { label: budget, title: budgetChipTitle(i.budgets), limit: true }
  const copilot = () => {
    const label = chipLabel(i.copilot)
    return label ? { label, title: chipTitle(i.copilot), limit: false } : null
  }
  const openrouter = () => {
    const label = openrouterChipLabel(i.openrouter)
    return label ? { label, title: openrouterChipTitle(i.openrouter), limit: false } : null
  }
  const window = (backend?: string) => {
    const w = providerWindowChip(i.providers, backend)
    return w ? { label: w.label, title: w.title, limit: w.warn } : null
  }
  const plan = (backend: string) => {
    const p = planChip(i.providers, backend)
    return p ? { label: p.label, title: p.title, limit: p.warn } : null
  }
  const chain = chainOf(i.settings)
  for (const row of chain) {
    const hit =
      row.service === 'chatgpt' ? plan(row.name) : row.service === 'copilot' ? copilot() : row.service === 'openrouter' ? openrouter() : window(row.name)
    if (hit) return hit
  }
  const any = copilot() ?? openrouter() ?? window()
  return any ?? { label: null, title: '', limit: false }
}
