import { useId, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { HqHttpError, hasWebToken } from '~/lib/hqAuth'
import { MODELS_QUERY_KEY, contextTokensLabel, fetchModels, pickBackground, pickModel, pickPlanModel, type BackgroundScope, type ModelList, type PickBackend, type PickModel } from '~/lib/modelApi'
import { t, type StringKey } from '~/strings'

const MODEL = 'm:'
const SERVICE = 'b:'
const PLAN = 'p:'
const COPILOT = 'GitHub Copilot'

function modelLabel(m: PickModel): string {
  const context = contextTokensLabel(m)
  const detail = [
    context ? (context.kind === 'm' ? t('settings_model_context_m') : t('settings_model_context_k', { k: context.k })) : null,
    m.preview ? t('settings_model_preview') : null,
  ].filter(Boolean)
  // The closed list shows one line, so each model names its service: two services can offer the same one.
  return [m.name, ...detail, COPILOT].join(' · ')
}

const note = (key: StringKey) => <p className="a-muted a-body-sm">{t(key)}</p>

function serviceLabel(b: PickBackend): string {
  return [b.model ?? b.backend, b.service ?? b.host].filter(Boolean).join(' · ')
}

/**
 * Which AI HQ uses, as a dropdown: the Copilot models the account can reach right now (1M-context
 * variants included) and the other AI services already set up. Without the owner's web token, or
 * from an HQ that predates the routes, it says the choice cannot be changed here.
 */
export function ModelPicker() {
  const id = useId()
  const client = useQueryClient()
  const owner = hasWebToken()
  const list = useQuery({ queryKey: MODELS_QUERY_KEY, queryFn: fetchModels, enabled: owner, retry: false, staleTime: 60_000 })
  const [line, setLine] = useState<string | null>(null)
  const pick = useMutation({
    mutationFn: async (choice: { target: string; name: string; plan?: boolean }) => {
      await (choice.plan ? pickPlanModel(choice.target) : pickModel(choice.target))
    },
    onSuccess: (_, choice) => {
      setLine(t('settings_model_switched', { name: choice.name }))
      void client.invalidateQueries({ queryKey: ['settings'] })
      void client.invalidateQueries({ queryKey: MODELS_QUERY_KEY })
    },
    onError: (error, choice) =>
      setLine(
        error instanceof HqHttpError && error.status === 400
          ? t('settings_model_failed_why', { name: choice.name, reason: error.message })
          : t('settings_model_failed', { name: choice.name }),
      ),
  })

  if (!owner || list.isError) return note('settings_ai_cannot_change')
  const data = list.data
  if (!data) return note('settings_model_loading')
  const plan = data.chatgpt ?? []
  // The plan's models stand in for its own row among the other services.
  const others = plan.length ? data.chain.filter((b) => !b.plan) : data.chain
  if (data.copilot.length === 0 && data.chain.length === 0 && plan.length === 0) return note('settings_model_empty')

  const activePlan = plan.find((m) => m.active)
  const activeModel = activePlan ? undefined : data.copilot.find((m) => m.active)
  const activeService = activePlan || activeModel ? undefined : others.find((b) => b.active)
  const value = activePlan ? PLAN + activePlan.id : activeModel ? MODEL + activeModel.id : activeService ? SERVICE + activeService.backend : ''

  const onChange = (next: string) => {
    setLine(null)
    if (next.startsWith(PLAN)) {
      const m = plan.find((x) => x.id === next.slice(PLAN.length))
      if (m) pick.mutate({ target: m.id, name: m.name, plan: true })
    } else if (next.startsWith(MODEL)) {
      const m = data.copilot.find((x) => x.id === next.slice(MODEL.length))
      if (m) pick.mutate({ target: m.id, name: m.name })
    } else if (next.startsWith(SERVICE)) {
      const b = data.chain.find((x) => x.backend === next.slice(SERVICE.length))
      if (b) pick.mutate({ target: b.backend, name: b.model ?? b.backend })
    }
  }

  return (
    <div className="a-field">
      <label htmlFor={id} className="a-field-label">
        {t('settings_model_row')}
      </label>
      <select id={id} className="a-input" value={value} disabled={pick.isPending} onChange={(e) => onChange(e.target.value)}>
        {value === '' && <option value="">{data.active_model}</option>}
        {plan.length > 0 && (
          <optgroup label={t('settings_model_chatgpt_label')}>
            {plan.map((m) => (
              <option key={m.id} value={PLAN + m.id}>
                {`${m.name} · ${t('chatgpt_title')}`}
              </option>
            ))}
          </optgroup>
        )}
        {data.copilot.length > 0 && (
          <optgroup label={t('settings_model_copilot_label')}>
            {data.copilot.map((m) => (
              <option key={m.id} value={MODEL + m.id}>
                {modelLabel(m)}
              </option>
            ))}
          </optgroup>
        )}
        {others.length > 0 && (
          <optgroup label={t('settings_model_other_label')}>
            {others.map((b) => (
              <option key={b.backend} value={SERVICE + b.backend}>
                {serviceLabel(b)}
              </option>
            ))}
          </optgroup>
        )}
      </select>
      <p className="a-cap a-muted">{t('settings_model_row_note')}</p>
      {data.stale && <p className="a-cap a-muted">{t('settings_model_stale')}</p>}
      {line && (
        <p role="status" className="a-body-sm">
          {line}
        </p>
      )}
      {data.background && <BackgroundPicker data={data} />}
    </div>
  )
}

const SAME = ''

const SCOPE_ROWS: { key: keyof BackgroundScope; label: StringKey }[] = [
  { key: 'compaction', label: 'settings_background_compaction' },
  { key: 'background', label: 'settings_background_turns' },
  { key: 'chat_auto', label: 'settings_background_chat_auto' },
]

/** The cheaper model for compaction and unattended turns, and which of those it takes. */
function BackgroundPicker({ data }: { data: ModelList }) {
  const id = useId()
  const client = useQueryClient()
  const [line, setLine] = useState<string | null>(null)
  const current = data.background
  const activeModel = data.copilot.find((m) => m.background)
  const activeService = activeModel ? undefined : data.chain.find((b) => b.background)
  const value = activeModel ? MODEL + activeModel.id : activeService ? SERVICE + activeService.backend : SAME
  const save = useMutation({
    mutationFn: (body: Parameters<typeof pickBackground>[0]) => pickBackground(body),
    onSuccess: (out) => {
      setLine(out.background_backend ? t('settings_background_set', { name: out.background_model ?? out.background_backend }) : t('settings_background_cleared'))
      void client.invalidateQueries({ queryKey: MODELS_QUERY_KEY })
    },
    onError: () => setLine(t('settings_background_failed')),
  })

  const onChange = (next: string) => {
    setLine(null)
    save.mutate({ model: next === SAME ? '' : next.slice(MODEL.length) }) // both prefixes are two characters
  }

  return (
    <div className="a-field">
      <label htmlFor={id} className="a-field-label">
        {t('settings_background_row')}
      </label>
      <select id={id} className="a-input" value={value} disabled={save.isPending} onChange={(e) => onChange(e.target.value)}>
        <option value={SAME}>{t('settings_background_same')}</option>
        {data.copilot.length > 0 && (
          <optgroup label={t('settings_model_copilot_label')}>
            {data.copilot.map((m) => (
              <option key={m.id} value={MODEL + m.id}>
                {modelLabel(m)}
              </option>
            ))}
          </optgroup>
        )}
        {data.chain.length > 0 && (
          <optgroup label={t('settings_model_other_label')}>
            {data.chain.map((b) => (
              <option key={b.backend} value={SERVICE + b.backend}>
                {serviceLabel(b)}
              </option>
            ))}
          </optgroup>
        )}
      </select>
      <p className="a-cap a-muted">{t('settings_background_note')}</p>
      {value !== SAME &&
        current &&
        SCOPE_ROWS.map((row) => (
          <label key={row.key} className="a-body-sm">
            <input type="checkbox" checked={current.scope[row.key]} disabled={save.isPending} onChange={(e) => save.mutate({ [row.key]: e.target.checked })} /> {t(row.label)}
          </label>
        ))}
      {line && (
        <p role="status" className="a-body-sm">
          {line}
        </p>
      )}
    </div>
  )
}
