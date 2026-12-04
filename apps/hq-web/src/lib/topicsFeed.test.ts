import { describe, expect, test } from 'bun:test'
import { parseView, type TopicsView } from './topicsApi'
import { feedMessages, feedRows, isNewerRev, pendingTail, prependPage, refreshFeed, type Feed } from './topicsFeed'
import { awayView, message, scaleView } from './topicsFixtures'
import { toThreadMessage, type ApiMessage } from './threadApi'

const view = (raw: unknown) => parseView(raw) as TopicsView
const msg = (id: string, createdAt: number) => ({ ...toThreadMessage(message(id, 'user', id, 10, 0) as ApiMessage), createdAt })

describe('refreshing the list', () => {
  test('a refresh with nothing held is the newest page', async () => {
    const calls: unknown[] = []
    const feed = await refreshFeed(async (a) => (calls.push(a), view(awayView())), null)
    expect(calls).toHaveLength(1)
    expect(feed.items).toHaveLength(5)
    expect(feed.older).toBe('c1:older')
    expect(feed.rev).toBe(7)
    expect(feed.view).toBe('topics')
  })

  test('it reads older pages until the item the reader started at is back, so their place holds', async () => {
    const pages: Record<string, TopicsView> = {
      '': view({ contract: 1, view: 'topics', rev: 5, items: [{ kind: 'message', item_id: 'c', message: message('c', 'user', 'c', 12) }], older: 'p2', newer: null }),
      p2: view({ contract: 1, view: 'topics', rev: 5, items: [{ kind: 'message', item_id: 'b', message: message('b', 'user', 'b', 11) }], older: 'p3', newer: null }),
      p3: view({ contract: 1, view: 'topics', rev: 5, items: [{ kind: 'message', item_id: 'a', message: message('a', 'user', 'a', 10) }], older: null, newer: null }),
    }
    const held: Feed = { items: view({ contract: 1, view: 'topics', rev: 4, items: [{ kind: 'message', item_id: 'b', message: message('b', 'user', 'b', 11) }] }).items, older: 'p3', rev: 4, view: 'topics' }
    const fetched: string[] = []
    const feed = await refreshFeed(async (a) => (fetched.push(a.before ?? ''), pages[a.before ?? '']), held)
    expect(fetched).toEqual(['', 'p2'])
    expect(feed.items.map((i) => i.itemId)).toEqual(['b', 'c'])
    expect(feed.older).toBe('p3')
  })

  test('it gives up after a few pages when the held item is gone (folded into a card)', async () => {
    let n = 0
    const endless = async () => view({ contract: 1, view: 'topics', rev: 5, items: [{ kind: 'message', item_id: `i${n++}`, message: message(`m${n}`, 'user', 'x', 10) }], older: `p${n}`, newer: null })
    const held: Feed = { items: view({ contract: 1, view: 'topics', rev: 4, items: [{ kind: 'message', item_id: 'gone', message: message('gone', 'user', 'x', 10) }] }).items, older: 'x', rev: 4, view: 'topics' }
    const feed = await refreshFeed(endless, held)
    expect(feed.items.length).toBeLessThanOrEqual(7)
  })

  test('an older page joins above and an item already held is not drawn twice', () => {
    const base = { items: view(awayView()).items.slice(3), older: 'x', rev: 7, view: 'topics' as const }
    const page = view({ contract: 1, view: 'topics', rev: 7, items: [{ kind: 'message', item_id: 'msg-u9', message: message('u9', 'user', 'dup', 15) }, { kind: 'message', item_id: 'new', message: message('n', 'user', 'n', 9) }], older: null, newer: null })
    const next = prependPage(base, page)
    expect(next.items.map((i) => i.itemId)).toEqual(['new', 'msg-u9', 'msg-a9'])
    expect(next.older).toBeNull()
  })

  test('an older page with nothing new ends the paging instead of being asked for again', () => {
    const base = { items: view(awayView()).items, older: 'x', rev: 7, view: 'topics' as const }
    expect(prependPage(base, view(awayView())).older).toBeNull()
  })

  test('a sync frame needs a rev newer than the one held, so our own echo does not refetch', () => {
    expect(isNewerRev(7, 8)).toBe(true)
    expect(isNewerRev(7, 7)).toBe(false)
    expect(isNewerRev(7, 3)).toBe(false)
  })
})

describe('what the list draws', () => {
  test('cards stay where the server put them, with a day label above the first of a day', () => {
    const rows = feedRows(view(awayView()).items)
    expect(rows.map((r) => (r.kind === 'topic' ? r.item.kind : r.kind))).toEqual(['day', 'card', 'card', 'card', 'message', 'message'])
  })

  test('a group and a card that needs the owner draw as separate rows', () => {
    const kinds = feedRows(view(scaleView()).items).flatMap((r) => (r.kind === 'topic' ? [r.item.kind] : []))
    expect(kinds).toEqual(['group', 'group', 'card', 'card'])
  })

  test('message runs still become work rows, and a card splits the run', () => {
    const w = (id: string, h: number) => ({ kind: 'message', item_id: id, message: message(id, 'assistant', `Sent ${id}`, h, 0, { meta: { work: { session_id: 's1', kind: 'driver_update' } } }) })
    const items = view({ contract: 1, view: 'topics', rev: 1, items: [w('a', 9), w('b', 9), awayView().items[0], w('c', 10)] }).items
    expect(feedRows(items).map((r) => r.kind)).toEqual(['work', 'day', 'topic', 'work'])
  })

  test('the message index counts from the first message of the whole list', () => {
    const items = view(awayView()).items
    const idx = feedRows(items).flatMap((r) => (r.kind === 'message' ? [r.index] : []))
    expect(idx).toEqual([0, 1])
  })

  test('the tail is what is not in the feed yet: unsent messages and newer saved ones, never a hidden older one', () => {
    const items = view(awayView()).items
    const newest = Math.max(...feedMessages(items).map((m) => m.createdAt))
    const stored = [msg('hidden-old', newest - 100_000), msg('u9', newest - 1), msg('newer', newest + 1000), msg('local-1', 5)]
    expect(pendingTail(items, stored).map((m) => m.messageId)).toEqual(['newer', 'local-1'])
  })
})
