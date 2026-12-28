import { hqJson } from './hqAuth'

/** What a connected client may reach: the gateway allowlist it is held to. */
export type GrantScope = 'read_only' | 'tasks' | 'notes' | 'agent' | 'full'

export interface ConnectRequest {
  client_name: string
  client_id: string
  redirect_host: string
  resource: string
  created_at: number
  expires_at: number
  armed_until: number | null
  default_scope: GrantScope
  /** What this app was last given. Absent from an older HQ. */
  previous_scope?: GrantScope | null
}

export const SCOPE_CHOICES = [
  { id: 'read_only', title: 'connect_scope_read_only_title', line: 'connect_scope_read_only_line' },
  { id: 'tasks', title: 'connect_scope_tasks_title', line: 'connect_scope_tasks_line' },
  { id: 'notes', title: 'connect_scope_notes_title', line: 'connect_scope_notes_line' },
  { id: 'agent', title: 'connect_scope_agent_title', line: 'connect_scope_agent_line' },
  { id: 'full', title: 'connect_scope_full_title', line: 'connect_scope_full_line' },
] as const satisfies readonly { id: GrantScope; title: string; line: string }[]

export const fetchConnectRequest = (id: string) =>
  hqJson<ConnectRequest>(`/api/oauth/requests/${encodeURIComponent(id)}`)
export const approveConnectRequest = (id: string, scope: GrantScope, label: string) =>
  hqJson<{ redirect: string }>(`/api/oauth/requests/${encodeURIComponent(id)}/approve`, 'POST', { scope, label })
export const denyConnectRequest = (id: string) =>
  hqJson<{ redirect: string }>(`/api/oauth/requests/${encodeURIComponent(id)}/deny`, 'POST')

/** `was` is the level on screen: HQ changes nothing when it has moved since. */
export const setGrantScope = (id: string, was: GrantScope, scope: GrantScope) =>
  hqJson<{ scope: GrantScope }>(`/api/oauth/grants/${encodeURIComponent(id)}/scope`, 'POST', { was, scope })

export interface ConnectorStatus {
  enabled: boolean
  url?: string
  armed_until?: number | null
}

export const fetchConnectorStatus = () => hqJson<ConnectorStatus>('/api/oauth/connector')
export const allowNewConnection = () => hqJson<{ armed_until: number }>('/api/oauth/connector/arm', 'POST')
export const closeConnectionWindow = () => hqJson<{ armed_until: null }>('/api/oauth/connector/disarm', 'POST')

const LOOPBACK_HOSTS = new Set(['localhost', '127.0.0.1'])
const CLAUDE_HOSTS = new Set(['claude.ai', 'claude.com'])

/** The server checked the redirect already; the page refuses anything else before navigating, so a bug there cannot turn this page into an open redirect. */
export function safeRedirect(target: string, registeredHost?: string): string | null {
  let url: URL
  try {
    url = new URL(target)
  } catch {
    return null
  }
  const claude = url.protocol === 'https:' && CLAUDE_HOSTS.has(url.hostname)
  const loopback = url.protocol === 'http:' && LOOPBACK_HOSTS.has(url.hostname)
  const registered = url.protocol === 'https:' && url.host === registeredHost
  return claude || loopback || registered ? url.toString() : null
}

const MS_PER_SECOND = 1000

export const unixToMs = (unixSeconds: number) => unixSeconds * MS_PER_SECOND
