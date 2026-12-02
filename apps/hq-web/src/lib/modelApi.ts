// The owner's model picker: what HQ can run on, and the one call that changes it. HQ keeps the
// choice in its config, so every chat and task follows it from the next message.

import { hqJson } from './hqAuth'

export interface PickModel {
  id: string
  name: string
  vendor: string | null
  /** Tokens the model holds at once, as Copilot lists it; null when Copilot does not say. */
  context: number | null
  /** A 1M-context variant. */
  million: boolean
  preview: boolean
  declared: boolean
  active: boolean
}

/** A configured AI service that is not in the Copilot list. */
export interface PickBackend {
  backend: string
  model: string | null
  host: string | null
  copilot: boolean
  active: boolean
}

export interface ModelList {
  active_model: string
  active_backend: string
  fetched_at: string | null
  /** The Copilot list is the last one HQ saved because it could not be refreshed. */
  stale: boolean
  note: string | null
  copilot: PickModel[]
  chain: PickBackend[]
}

export const MODELS_QUERY_KEY = ['models'] as const

export const fetchModels = () => hqJson<ModelList>('/api/models')

/** `model` is a Copilot model id or a configured service's name. */
export const pickModel = (model: string) =>
  hqJson<{ ok: boolean; changed: boolean; active_model: string; active_backend: string }>('/api/model', 'POST', { model })

/** What a row of the list says under its name. */
export function contextTokensLabel(m: PickModel): { kind: 'm' } | { kind: 'k'; k: number } | null {
  if (m.million) return { kind: 'm' }
  if (m.context == null) return null
  return { kind: 'k', k: Math.max(1, Math.round(m.context / 1000)) }
}
