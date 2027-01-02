// Apps that read notes: the keys the owner makes for another app to read chosen folders and send
// notes into one folder (`/api/app-keys`, docs/APP_NOTES.md). HQ shows a key once and keeps only
// its hash.

import { hqJson } from './hqAuth'

export interface AppKey {
  id: string
  name: string
  folders: string[]
  inbox: string
  include_private: boolean
  /** Unix seconds. */
  created_at: number
  last_used_at: number | null
  /** Why the key is on hold. A held key is refused. */
  hold: string | null
}

export interface NewAppKey {
  name: string
  folders: string[]
  inbox: string
  include_private: boolean
}

export const APP_KEYS_QUERY_KEY = ['app-keys'] as const

export const listAppKeys = () => hqJson<{ keys: AppKey[] }>('/api/app-keys')
export const makeAppKey = (body: NewAppKey) => hqJson<{ id: string; key: string }>('/api/app-keys', 'POST', body)
export const removeAppKey = (id: string) => hqJson<{ success: boolean }>(`/api/app-keys/${encodeURIComponent(id)}`, 'DELETE')

/** The folder an app saves into when the owner types none. Characters a path cannot hold are left out. */
export function defaultInbox(name: string): string {
  const safe = name.replace(/[\\/:*?"<>|]/g, ' ').replace(/\s+/g, ' ').trim().replace(/^\.+/, '')
  return safe ? `Notebooks/Inbox/${safe}` : ''
}

/** `Notebooks/Ideas` reads as `Ideas`: every folder here is under Notebooks. */
export const shortFolder = (folder: string) => folder.replace(/^Notebooks\//, '')
