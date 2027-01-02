import { hqJson } from './hqAuth'
import type { StepWords } from './stepText'

/** How one of them reaches HQ: the server says, the screen words it. */
export type Via = 'key' | 'connection' | 'helper' | 'shared_key' | 'device' | 'owner' | 'other'

export interface Who {
  id: string
  name: string
  via: Via
  changed: number
  opened: number
  searched: number
  failed: number
  last_at: string
}

export interface Step {
  tool: string
  words: StepWords
  count: number
  failed: number
}

export interface Change {
  field: string
  before: unknown
  after: unknown
}

export interface Thing {
  key: string
  kind: 'task' | 'note' | 'tool'
  title: string
  ref: string | null
  who: string
  who_name: string
  via: Via
  steps: Step[]
  changes: Change[]
  opened: number
  failed: number
  error: string | null
  last_at: string
}

export interface Working {
  who: string
  task: string
  title: string
  name: string
  via: Via
  since: string
  seen_at: string
  line: string | null
}

export interface Activity {
  who: Who[]
  things: Thing[]
  working: Working[]
  more: boolean
}

export interface AgentKey {
  id: string
  name: string
  can: 'read' | 'notes' | 'agent'
  paused: boolean
  /** Paused because HQ was restored from a copy, which cannot know what was revoked since. */
  held?: boolean
  key_hint: string
  last_used_at: string | null
}

export interface Connection {
  id: string
  name: string
  can: 'read_only' | 'tasks' | 'notes' | 'agent' | 'full'
  /** Waiting for the owner to turn it back on, after HQ was moved or restored from a copy. */
  held?: boolean
  last_used_at: string | null
}

export interface Reach {
  keys: AgentKey[]
  connections: Connection[]
}

export type When = 'today' | 'yesterday' | 'week'

export const WHENS: When[] = ['today', 'yesterday', 'week']

const WEEK_DAYS = 7

/** The span a chip stands for, cut at this device's own midnights. */
export function span(when: When, now: Date = new Date()): { since: string; until?: string } {
  const midnight = (daysBack: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysBack).toISOString()
  if (when === 'yesterday') return { since: midnight(1), until: midnight(0) }
  return { since: midnight(when === 'week' ? WEEK_DAYS - 1 : 0) }
}

export function fetchActivity(when: When, who: string | null): Promise<Activity> {
  const q = new URLSearchParams(span(when) as Record<string, string>)
  if (who) q.set('who', who)
  return hqJson<Activity>(`/api/agent-activity?${q.toString()}`)
}

export const fetchReach = () => hqJson<Reach>('/api/agents')
export const setKeyPaused = (id: string, paused: boolean) =>
  hqJson<{ paused: boolean }>(`/api/agents/${encodeURIComponent(id)}/${paused ? 'pause' : 'resume'}`, 'POST')
export const turnBackOn = (id: string) => hqJson<{ resumed: boolean }>(`/api/oauth/grants/${encodeURIComponent(id)}/resume`, 'POST')
export const disconnect = (id: string) => hqJson<{ revoked: boolean }>(`/api/oauth/grants/${encodeURIComponent(id)}/revoke`, 'POST')
