// Connecting a ChatGPT plan with "Sign in with ChatGPT". The server runs the sign-in and keeps the
// tokens (never sent here). This page opens ChatGPT and, when the browser cannot reach HQ by
// itself, hands back the address it landed on.

import { hqJson } from './hqAuth'

export type ChatgptPhase = 'idle' | 'waiting' | 'checking' | 'done' | 'failed'

export interface ChatgptState {
  phase: ChatgptPhase
  /** Signed in, and ChatGPT is in HQ's model list. */
  connected: boolean
  email: string | null
  model: string | null
  /** HQ answers your messages with the plan. */
  answering: boolean
  /** The plan is also used for work HQ does on its own. */
  background: boolean
  usage_url: string
  authorize_url?: string
  reason?: string
  message?: string
  next?: string
  /** A pasted address that did not count, while the sign-in keeps waiting. */
  rejected?: { message: string; next: string }
  /** After signing out: whether OpenAI confirmed it. */
  withdrawn?: boolean
}

export interface ChatgptModel {
  id: string
  name: string
}

const PATH = '/api/chatgpt'

export const fetchChatgpt = () => hqJson<ChatgptState>(PATH)

export const startChatgpt = (answer: boolean, background: boolean) =>
  hqJson<ChatgptState>(`${PATH}/signin`, 'POST', { answer, background })

export const pasteChatgpt = (url: string) => hqJson<ChatgptState>(`${PATH}/signin/callback`, 'POST', { url: url.trim() })

export const cancelChatgpt = () => hqJson<ChatgptState>(`${PATH}/signin`, 'DELETE')

export const signOutChatgpt = () => hqJson<ChatgptState>(`${PATH}/signout`, 'POST')

export const changeChatgpt = (change: { model?: string; answer?: boolean; background?: boolean }) =>
  hqJson<ChatgptState>(`${PATH}/settings`, 'POST', change)

export const fetchChatgptModels = () => hqJson<{ models: ChatgptModel[] }>(`${PATH}/models`).then((r) => r.models)

/** The page keeps asking while ChatGPT is being waited on. */
export const isWaiting = (s: ChatgptState | null) => s?.phase === 'waiting' || s?.phase === 'checking'

/** Only an https address is ever opened. */
export const safeLink = (url: string | undefined) => (url?.startsWith('https://') ? url : undefined)
