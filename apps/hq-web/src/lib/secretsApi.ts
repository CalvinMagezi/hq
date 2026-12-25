import { hqJson } from './hqAuth'

export const PENDING_SECRETS_QUERY_KEY = ['pending-secrets'] as const
export const SECRET_REQUEST_SOURCE = 'secret-request'

export interface SecretVarSpec {
  name: string
  label?: string
  optional?: boolean
}

export interface PendingSecretRequest {
  request_id: string
  thread_id?: string | null
  host: string
  target_kind: 'lockbox' | 'repo_env' | 'host_keychain' | 'helper_env' | 'convex_env' | 'vercel_env' | string
  cwd: string
  env_file: string
  environment?: string
  session_id?: string
  service_name?: string
  vars: SecretVarSpec[]
  reason: string
  created_at: string
  expires_at: string
  /** Lockbox requests: the items, with the account name when the request came with it. */
  lockbox?: LockboxTarget | null
}

export interface LockboxItemInfo {
  name: string
  label: string
  account?: string | null
}

export interface LockboxTarget extends LockboxItemInfo {
  more?: LockboxItemInfo[]
}

/** "item: account" for each Lockbox item whose account came with the request. */
export function lockboxAccounts(request: PendingSecretRequest): string[] {
  const target = request.lockbox
  if (!target) return []
  return [target, ...(target.more ?? [])]
    .filter((item) => item.account)
    .map((item) => `${item.name}: ${item.account}`)
}

export interface SecretResolution {
  status: 'delivered' | 'cancelled' | 'expired'
  request_id: string
  vars_delivered: string[]
  target_summary: string
}

interface PendingSecretsResponse {
  requests: PendingSecretRequest[]
}

export async function listPendingSecrets(): Promise<PendingSecretRequest[]> {
  const res = await hqJson<PendingSecretsResponse>('/api/secrets/pending')
  return res.requests ?? []
}

export async function fulfillSecretRequest(
  id: string,
  values: Record<string, string>,
): Promise<SecretResolution> {
  return hqJson<SecretResolution>(`/api/secrets/fulfill/${encodeURIComponent(id)}`, 'POST', {
    values,
  })
}

export async function cancelSecretRequest(id: string): Promise<SecretResolution> {
  return hqJson<SecretResolution>(`/api/secrets/cancel/${encodeURIComponent(id)}`, 'POST')
}

/** Permanent metadata-only receipt line shown after fulfillment or cancellation. */
export function secretReceiptText(res: SecretResolution): string {
  if (res.status === 'delivered') {
    const vars = res.vars_delivered.join(', ')
    return `Delivered ${vars} -> ${res.target_summary} (not saved in chat)`
  }
  if (res.status === 'cancelled') {
    return `Cancelled secret request for ${res.target_summary}`
  }
  return `Expired secret request for ${res.target_summary}`
}

export interface ScrubOutcome {
  scrubbed: { messages: number; search_rows: number; fold_summaries: number; memories: number; tool_logs: number }
  rotate_the_key: string
}

/** Cuts a pasted secret out of every stored copy. Names the message and a mode, never the secret. */
export async function scrubSecret(messageId: string, mode: 'auto' | 'full_message' = 'auto'): Promise<ScrubOutcome> {
  return hqJson<ScrubOutcome>(`/api/chat/messages/${encodeURIComponent(messageId)}/scrub-secret`, 'POST', { mode })
}
