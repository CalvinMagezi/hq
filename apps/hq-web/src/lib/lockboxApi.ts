// The Lockbox: the owner's keys for online tools (`/api/lockbox`, docs/security/LOCKBOX.md). Only the
// owner's own apps may call these routes, and no answer ever holds a key.

import { hqFetch, hqJson, readJson } from './hqAuth'

export const LOCKBOX_QUERY_KEY = ['lockbox'] as const

export type SendAs = 'bearer' | 'basic' | 'nowhere' | { header: string }

export interface LockboxItem {
  name: string
  label: string
  kind: 'api_key' | 'sign_in' | 'website_login' | string
  origins: string[]
  send_as: SendAs
  on: boolean
  updated_at: number
}

/** `hq` and `owner`, or a named helper or device. */
export type LockboxWho = 'hq' | 'owner' | { agent: string } | { device: string }

export interface LockboxPermission {
  who: LockboxWho
  item: string
  access: 'read' | 'change'
  until?: number
}

export interface LockboxUse {
  at: number
  who: string
  item: string
  what: string
  ok: boolean
}

/** What became of a file of logins: numbers only. */
export interface Imported {
  added: number
  changed: number
  same: number
  left_out: number
}

export interface Lockbox {
  items: LockboxItem[]
  /** Whose each website login is, by its name. */
  accounts?: Record<string, string>
  /** Only on the answer to an import. */
  imported?: Imported
  shut: boolean
  /** Why nothing in it can be used now, in words. */
  trouble: string | null
  permissions: LockboxPermission[]
  uses: LockboxUse[]
  known_tools?: KnownTool[]
}

export interface NewKey {
  name: string
  label: string
  sites: string[]
  send_as: string
  values: Record<string, string>
  replace: boolean
}

/** A Google sign-in to begin: a new one, or `again` with the name of one that is there. */
export interface GoogleSignIn {
  again: string
  client_id: string
  client_secret: string
  reach: 'read' | 'read_and_save'
}
/** Gives the address at Google to open, or null when HQ said no. */
export type BeginGoogle = (s: GoogleSignIn) => Promise<string | null>

/** A tool with an MCP server to connect, or `again` with the name of one that is there. */
export interface ToolSignIn {
  again?: string
  label?: string
  url?: string
  client_id?: string
  client_secret?: string
  on_its_own?: boolean
}
/** The address to sign in at, `'open'` when the tool wanted no sign-in, or null when HQ said no. */
export type BeginTool = (s: ToolSignIn) => Promise<string | null>
export const TOOL_OPEN = 'open'

/** A tool whose address HQ knows. */
export interface KnownTool {
  label: string
  url: string
}

/** A browser HQ can sign in to, when it has to ask which. */
export interface BrowserChoice {
  computer: string
  profile: string
  label: string
}

/** Where a "Sign in" press stands. */
export type SignInRun = { id: string } & (
  | { state: 'waiting'; card: string; title: string; text: string }
  | { state: 'signing_in' | 'declined' | 'expired' }
  | { state: 'done' | 'failed'; message: string }
  | { state: 'choose'; choices: BrowserChoice[] }
)

export const signInGoing = (run: SignInRun | undefined): boolean => run?.state === 'waiting' || run?.state === 'signing_in'

/** One change; HQ answers it with the whole Lockbox as it now is. */
export type LockboxChange = () => Promise<Lockbox>
export type Done = () => void
/** Asks HQ for the address to sign in at. */
export type Begin = () => Promise<string>
/** Which sign-in is being made: a name to renew, empty for a new one, null for none. */
export type SetAgain = (again: string | null) => void

const item = (name: string) => `/api/lockbox/items/${encodeURIComponent(name)}`

export const lockboxApi = {
  show: () => hqJson<Lockbox>('/api/lockbox'),
  put: (key: NewKey) => hqJson<Lockbox>('/api/lockbox/items', 'POST', key),
  /** The file a password manager exported, as it is. */
  importLogins: (csv: string) => hqFetch('/api/lockbox/logins/import', { method: 'POST', body: csv }).then((r) => readJson<Lockbox>(r)),
  remove: (name: string) => hqJson<Lockbox>(item(name), 'DELETE'),
  setOn: (name: string, on: boolean) => hqJson<Lockbox>(`${item(name)}/on`, 'POST', { on }),
  /** Signs in to the login's site in the owner's Chrome, asking first. */
  signIn: (name: string, where?: BrowserChoice) =>
    hqJson<SignInRun>(`${item(name)}/sign-in`, 'POST', where ? { computer: where.computer, profile: where.profile } : {}),
  signInStatus: (id: string) => hqJson<SignInRun>(`/api/lockbox/sign-ins/${encodeURIComponent(id)}`),
  setShut: (shut: boolean) => hqJson<Lockbox>('/api/lockbox/shut', 'POST', { shut }),
  /** The address at Google the owner signs in at. */
  connectGoogle: (s: GoogleSignIn) => hqJson<{ url: string }>('/api/lockbox/google/connect', 'POST', s).then((r) => r.url),
  finishGoogle: (address: string) => hqJson<Lockbox>('/api/lockbox/google/finish', 'POST', { address }),
  connectTool: (s: ToolSignIn) => hqJson<{ url: string | null }>('/api/lockbox/tools/connect', 'POST', s).then((r) => r.url ?? TOOL_OPEN),
  finishTool: (address: string) => hqJson<Lockbox>('/api/lockbox/tools/finish', 'POST', { address }),
  disallow: (p: LockboxPermission) => hqJson<Lockbox>('/api/lockbox/permissions/remove', 'POST', { who: p.who, item: p.item }),
}

export const whoName = (who: LockboxWho): string =>
  typeof who === 'string' ? who : 'agent' in who ? who.agent : who.device

const GOOGLE_SITE = 'oauth2.googleapis.com'
export const isGoogle = (i: LockboxItem): boolean => i.kind === 'sign_in' && i.origins.some((o) => siteName(o) === GOOGLE_SITE)

/** A sign-in to a tool that is not Google. */
export const isTool = (i: LockboxItem): boolean => i.kind === 'sign_in' && !isGoogle(i)

export const isLogin = (i: LockboxItem): boolean => i.kind === 'website_login'

/** A site without the part every site has. */
export const siteName = (origin: string): string => origin.replace(/^https:\/\//, '')

/** The short name HQ calls a key by, from what the owner calls it: "Notion, work" gives `notion-work`. */
export function nameFrom(label: string): string {
  return label
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48)
    .replace(/-+$/, '')
}

/** A website login's name is stricter: `my_shop`, starting with a letter, 32 at most. */
export const loginNameFrom = (label: string): string =>
  nameFrom(label).replace(/-/g, '_').replace(/^(?=\d)/, 'site_').slice(0, 32).replace(/_+$/, '')

/** The sites typed in one box: separated by commas, spaces or lines. */
export const sitesFrom = (text: string): string[] => text.split(/[\s,]+/).filter(Boolean)
