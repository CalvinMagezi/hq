// The main chat as the server draws it with `view=topics`: cards, markers, tag headers and messages in one list, paged by
// visible items. Pure helpers here; the hook that calls them is `components/chat/useTopicsFeed.ts`.

import type { ThreadMessage } from '~/store/threadStore'
import type { TopicItem, TopicRef, TopicsView } from './topicsApi'
import { buildRows, type RowItem } from './workRows'

export type NonMessageItem = Exclude<TopicItem, { kind: 'message' }>

/** Fetches the page before the oldest loaded item. */
export type LoadOlder = () => Promise<void>

/** What the list draws: bubbles and work rows as in the flat chat, plus the topic items and a day label above the first of a day. */
export type MessageRow = Extract<RowItem, { kind: 'message' }> & { topic?: TopicRef }
export type FeedRow = Exclude<RowItem, { kind: 'message' }> | MessageRow | { kind: 'topic'; item: NonMessageItem } | { kind: 'day'; id: string; at: string }

export interface Feed {
  items: TopicItem[]
  /** Cursor for the next older page, or null at the start of the chat. */
  older: string | null
  rev: number
  /** `flat` means the server drew nothing as a topic: the flat chat is the right thing to draw. */
  view: 'topics' | 'flat'
}

export const EMPTY_FEED: Feed = { items: [], older: null, rev: 0, view: 'flat' }

/** The page fetcher the refresh needs; the real one is `topicsApi.view`. */
export type ViewFetcher = (args: { before?: string | null }) => Promise<TopicsView>

/** How many extra pages a refresh reads to get back to the oldest item the reader had on screen. */
const MAX_REFRESH_PAGES = 6

/**
 * The newest page, then older ones until the item the reader's list started at is back, so a refetch after a topic change
 * leaves the same things in the same order and the reader keeps their place (contract rule 4).
 */
export async function refreshFeed(fetch: ViewFetcher, previous: Feed | null): Promise<Feed> {
  const first = await fetch({})
  let items = first.items
  let older = first.older
  const anchor = previous?.items[0]?.itemId
  let pages = 0
  while (anchor && older && !items.some((i) => i.itemId === anchor) && pages < MAX_REFRESH_PAGES) {
    const page = await fetch({ before: older })
    items = [...page.items, ...items]
    older = page.older
    pages++
  }
  return { items, older, rev: first.rev, view: first.view }
}

/** An older page joined above what is loaded; an item already there is not drawn twice. */
export function prependPage(feed: Feed, page: TopicsView): Feed {
  const have = new Set(feed.items.map((i) => i.itemId))
  const fresh = page.items.filter((i) => !have.has(i.itemId))
  // A page that adds nothing new would be asked for again at once: treat it as the start of the chat.
  return { ...feed, items: [...fresh, ...feed.items], older: fresh.length === 0 ? null : page.older }
}

/** Whether a `topics:sync` frame says something this client has not seen. */
export const isNewerRev = (heldRev: number, frameRev: number): boolean => frameRev > heldRev

/** The messages the feed holds, for lookups (the quoted line of a reply, quick replies). */
export function feedMessages(items: TopicItem[]): ThreadMessage[] {
  return items.flatMap((i) => (i.kind === 'message' ? [i.message] : []))
}

/**
 * Messages saved or typed here that the feed has not caught up with: unsent ones, and anything newer than the feed's last
 * message. A hidden older message in the flat store is never one of them.
 */
export function pendingTail(items: TopicItem[], stored: ThreadMessage[]): ThreadMessage[] {
  const have = new Set(feedMessages(items).map((m) => m.messageId))
  const newest = feedMessages(items).reduce((max, m) => Math.max(max, m.createdAt), 0)
  const unsaved = (m: ThreadMessage) => m.messageId.startsWith('local-') || m.messageId.startsWith('streamed-')
  return stored.filter((m) => !have.has(m.messageId) && (unsaved(m) || m.createdAt > newest))
}

const dayKey = (at: string) => {
  const d = new Date(at)
  return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`
}

const itemAt = (item: NonMessageItem): string => {
  switch (item.kind) {
    case 'card':
      return item.lastActivityAt
    case 'group':
      return item.lastAt
    default:
      return item.at
  }
}

/** The list to draw: message runs become bubbles and work rows, the rest stay as items, in the server's order. */
export function feedRows(items: TopicItem[], tail: ThreadMessage[] = []): FeedRow[] {
  const rows: FeedRow[] = []
  // A message that belongs to a topic cannot be edited or regenerated from the main chat (the server refuses it).
  const topicOf = new Map<string, TopicRef>()
  for (const i of items) if (i.kind === 'message' && i.topic) topicOf.set(i.message.messageId, i.topic)
  let run: ThreadMessage[] = []
  let lastDay = ''
  let before = 0
  const flush = () => {
    if (run.length === 0) return
    // `index` counts from the first message of the whole list, as in the flat chat.
    for (const r of buildRows(run)) rows.push(r.kind === 'message' ? { ...r, index: before + r.index, topic: topicOf.get(r.message.messageId) } : r)
    before += run.length
    run = []
  }
  for (const item of items) {
    if (item.kind === 'message') {
      run.push(item.message)
      continue
    }
    flush()
    // A day label above the first card, group or header of a day, as the boards draw it ("Earlier today", "Monday").
    if (item.kind === 'card' || item.kind === 'group') {
      const at = itemAt(item)
      const day = at ? dayKey(at) : ''
      if (day && day !== lastDay) rows.push({ kind: 'day', id: `day:${item.itemId}`, at })
      if (day) lastDay = day
    }
    rows.push({ kind: 'topic', item })
  }
  run.push(...tail)
  flush()
  return rows
}

/** Visible bubbles for lookups: the feed's messages and the pending tail. */
export const lookupMessages = (items: TopicItem[], tail: ThreadMessage[]): ThreadMessage[] => [...feedMessages(items), ...tail]
