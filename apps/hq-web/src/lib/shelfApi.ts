import { hqJson } from './hqAuth'

/** What the Shelf lists: files HQ made, files you shared, links from either side, or messages you starred. */
export type ShelfTab = 'made' | 'shared' | 'links' | 'saved'

export interface ShelfItem {
  kind: 'file' | 'link' | 'message'
  by: 'you' | 'hq'
  /** The file's name, the address for a link, or the start of a starred message. */
  name: string
  /** A vault path, for a file. */
  path?: string
  mime?: string
  size?: number
  threadId: string
  threadTitle: string
  messageId: string
  createdAt: number
}

interface ApiShelfItem {
  kind: string
  by: string
  name: string
  path?: string
  mime?: string
  size?: number
  thread_id: string
  thread_title: string
  message_id: string
  created_at: string
}

export function toShelfItem(i: ApiShelfItem): ShelfItem {
  return {
    kind: i.kind === 'link' ? 'link' : i.kind === 'message' ? 'message' : 'file',
    by: i.by === 'you' ? 'you' : 'hq',
    name: i.name,
    path: i.path,
    mime: i.mime,
    size: i.size,
    threadId: i.thread_id,
    threadTitle: i.thread_title,
    messageId: i.message_id,
    createdAt: new Date(i.created_at).getTime(),
  }
}

/** The query string for one tab. */
export function shelfQuery(tab: ShelfTab): string {
  if (tab === 'links') return 'kind=links'
  if (tab === 'saved') return 'kind=saved'
  return `kind=files&by=${tab === 'made' ? 'hq' : 'you'}`
}

export async function fetchShelf(tab: ShelfTab): Promise<ShelfItem[]> {
  const res = await hqJson<{ items: ApiShelfItem[] }>(`/api/shelf?${shelfQuery(tab)}`)
  return res.items.map(toShelfItem)
}

/** The host of an address, for the line a link is known by; the whole address when it will not parse. */
export function linkHost(url: string): string {
  try {
    return new URL(url).host
  } catch {
    return url
  }
}

/** Only web addresses are opened from the Shelf, never another scheme a saved message might hold. */
export function isWebUrl(url: string): boolean {
  try {
    const { protocol } = new URL(url)
    return protocol === 'https:' || protocol === 'http:'
  } catch {
    return false
  }
}
