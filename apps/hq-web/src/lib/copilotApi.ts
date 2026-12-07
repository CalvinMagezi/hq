// Connecting a GitHub Copilot seat: personal or an organization's. The server runs the sign-in and
// keeps the token (never sent here); this page shows the code and what the server reports.

import { hqJson } from './hqAuth'

export type CopilotPhase = 'idle' | 'code' | 'checking' | 'done' | 'failed'

export interface CopilotState {
  phase: CopilotPhase
  /** HQ has a Copilot backend and a sign-in to use it with. */
  connected: boolean
  /** Where that sign-in comes from: this page's sign-in, or a token set on the computer. */
  source: 'signin' | 'environment' | 'none'
  host: string | null
  user_code?: string
  verification_uri?: string
  expires_in?: number
  line?: string
  model?: string
  /** A failure, in the server's words: what happened, and the one thing to do next. */
  reason?: string
  message?: string
  next?: string
}

export const COPILOT_PATH = '/api/copilot/signin'

export const fetchCopilot = () => hqJson<CopilotState>(COPILOT_PATH)

export const startCopilot = (host: string) => hqJson<CopilotState>(COPILOT_PATH, 'POST', host.trim() ? { host: host.trim() } : {})

export const cancelCopilot = () => hqJson<CopilotState>(COPILOT_PATH, 'DELETE')

export const signOutCopilot = () => hqJson<{ ok: boolean; removed: boolean; still_set_by_environment: boolean }>('/api/copilot/signout', 'POST')

/** The page keeps asking while GitHub is being waited on. */
export const isWaiting = (s: CopilotState | null) => s?.phase === 'code' || s?.phase === 'checking'

/** A company address looks like name.ghe.com; github.com (or nothing) is the usual one. */
export function hostLooksRight(text: string): boolean {
  const t = text.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/\/+$/, '')
  return t === '' || t === 'github.com' || /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.ghe\.com$/.test(t)
}

/** Seconds as "14 minutes" or "45 seconds", for the code's remaining life. */
export function remaining(seconds: number | undefined): { unit: 'm' | 's'; n: number } {
  const s = Math.max(0, Math.floor(seconds ?? 0))
  return s >= 90 ? { unit: 'm', n: Math.round(s / 60) } : { unit: 's', n: s }
}
