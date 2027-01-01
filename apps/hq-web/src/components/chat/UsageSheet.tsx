import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Sheet } from '~/components/ui/Sheet'
import { Bar, CopilotCard, ProviderCard } from '~/components/settings/UsageLimits'
import { budgetsQuery, pct, providersQuery, usd, type BudgetStatus, type ModelTotal } from '~/lib/usageApi'
import { compactNumber } from '~/lib/chart'
import { fetchSettings } from '~/lib/settingsApi'
import { spanWords, standingWords } from '~/lib/spendLimits'
import { t } from '~/strings'

const MS_PER_HOUR = 3_600_000

/** One limit as the sheet draws it: no edit menu, that lives on Spending. */
function Limit({ b }: { b: BudgetStatus }) {
  const calm = b.state === 'ok'
  const hours = Math.max(0, (b.resets_at * 1000 - Date.now()) / MS_PER_HOUR)
  return (
    <div className="flex flex-col gap-1" data-testid="usage-limit">
      <div className="st-fact-row a-body-sm">
        <b>{b.name}</b>
        <span className="a-muted">
          {t('spend_of', { spent: usd(b.spent_usd), limit: usd(b.limit_usd) })} · {pct(b.pct)}
        </span>
      </div>
      <Bar value={b.pct} calm={calm} />
      <p className={`a-body-sm ${calm ? 'a-muted' : 'a-warn-t'}`}>{standingWords(b, spanWords(hours))}</p>
    </div>
  )
}

/** The tokens each model used, the heaviest first. */
function ModelTokens({ models }: { models: ModelTotal[] }) {
  return (
    <div className="flex flex-col gap-2" data-testid="usage-models">
      <b className="a-body-sm">{t('usage_models_title')}</b>
      {models.map((m) => (
        <div key={m.model} className="flex flex-col">
          <span className="a-body-sm">{m.model}</span>
          <span className="a-cap a-muted">
            {t(m.cache_write_tokens ? 'usage_models_row_stored' : 'usage_models_row', {
              input: compactNumber(m.input_tokens),
              cached: `${m.input_tokens > 0 ? Math.min(100, Math.round((m.cache_read_tokens / m.input_tokens) * 100)) : 0}%`,
              output: compactNumber(m.output_tokens),
              stored: compactNumber(m.cache_write_tokens ?? 0),
            })}
          </span>
        </div>
      ))}
      <p className="a-cap a-muted">{t('usage_sheet_record')}</p>
    </div>
  )
}

/** What is left and what was spent, over the chat: the limits and each AI service, with the two places to change them. */
export function UsageSheet({ onClose }: { onClose: () => void }) {
  const model = useQuery({ queryKey: ['settings'], queryFn: fetchSettings, staleTime: 60_000, retry: false, select: (s) => s.model.active }).data
  const budgets = useQuery(budgetsQuery)
  const providers = useQuery(providersQuery)
  return (
    <Sheet title={t('usage_sheet_title')} onClose={onClose} placement="side">
      <div className="flex flex-col gap-3">
        {model && <p className="a-body-sm a-muted">{model}</p>}
        {(budgets.isLoading || providers.isLoading) && (
          <p className="a-loading a-muted" role="status">
            {t('spend_loading')}
          </p>
        )}
        {(budgets.isError || providers.isError) && (
          <p className="a-body-sm a-warn-t" role="alert">
            {t('spend_load_failed')}
          </p>
        )}
        {budgets.data?.budgets.map((b) => <Limit key={b.name} b={b} />)}
        <CopilotCard />
        {providers.data?.backends.map((p) => <ProviderCard key={p.backend} p={p} />)}
        {!!providers.data?.models?.length && <ModelTokens models={providers.data.models} />}
        <Link to="/settings/spending" className="a-link" onClick={onClose}>
          {t('row_spending')}
        </Link>
        <Link to="/settings" className="a-link" onClick={onClose}>
          {t('usage_sheet_service')}
        </Link>
      </div>
    </Sheet>
  )
}
