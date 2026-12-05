import { describe, expect, test } from 'bun:test'
import { parseAction, parseConfig, parseDetail, parseItem, parseView } from './topicsApi'
import { awayView, config, flatView, markerItem, scaleView, settledView } from './topicsFixtures'

describe('the topics wire', () => {
  test('the config needs the switch; the rest has the contract defaults', () => {
    expect(parseConfig(config(true))).toEqual({ contract: 1, enabled: true, foldAfterMinutes: 60, settleAfterDays: 7 })
    expect(parseConfig({ contract: 1 })).toBeNull()
    expect(parseConfig(null)).toBeNull()
  })

  test('a view carries cards, markers, groups, headers and messages in order', () => {
    const v = parseView(awayView())
    expect(v?.view).toBe('topics')
    expect(v?.rev).toBe(7)
    expect(v?.items.map((i) => i.kind)).toEqual(['card', 'card', 'card', 'message', 'message'])
    expect(v?.older).toBe('c1:older')
    expect(v?.newer).toBeNull()
    expect(parseView(scaleView())?.items.map((i) => i.kind)).toEqual(['group', 'group', 'card', 'card', 'message'])
    expect(parseView(settledView())?.items.map((i) => i.kind)).toEqual(['tag_header', 'message', 'message', 'tag_header', 'message'])
  })

  test('a card keeps its state and the line', () => {
    const card = parseView(awayView())?.items[1]
    expect(card?.kind === 'card' && [card.topic.name, card.needsOwner, card.running, card.line, card.count, card.firstAt?.length ? 'first' : '']).toEqual(['Personal website', true, false, '3 PRs wait for your review.', 52, 'first'])
  })

  test('an unknown kind, an item with no id and a card with no topic are skipped, not an error', () => {
    const raw = awayView()
    const v = parseView({ ...raw, items: [{ kind: 'from_the_future', item_id: 'x', anything: 1 }, { kind: 'card', topic: raw.items[0] }, { kind: 'message' }, ...raw.items, 7, null] })
    expect(v?.items).toHaveLength(raw.items.length)
  })

  test('unknown fields are ignored', () => {
    const item = parseItem({ ...markerItem(), brand_new_field: { a: 1 } })
    expect(item?.kind).toBe('marker')
  })

  test('a flat answer says so, and a body with no items is not a view', () => {
    expect(parseView(flatView())?.view).toBe('flat')
    expect(parseView({ contract: 1 })).toBeNull()
  })

  test('a message item is a chat message as the flat route sends it', () => {
    const m = parseView(flatView())?.items[0]
    expect(m?.kind === 'message' && [m.message.messageId, m.message.role, m.message.content]).toEqual(['m1', 'user', 'Hello'])
  })

  test('an action answer needs ok and gives the undo event and the topics it changed', () => {
    const a = parseAction({ ok: true, rev: 8, undo_event: 4, topics: [{ id: 't1', tag: 'a', name: 'A', state: 'open', kept_open: false, message_count: 3, folded: true, needs_owner: false, running: false, created_at: '', last_activity_at: '' }], fold_id: 'f1' })
    expect(a).toMatchObject({ rev: 8, undoEvent: 4, foldId: 'f1' })
    expect(a?.topics[0]).toMatchObject({ id: 't1', folded: true, messageCount: 3 })
    expect(parseAction({ ok: false })).toBeNull()
  })

  test('a topic page reads its tasks, helpers, pull requests and summary', () => {
    const d = parseDetail({
      topic: { id: 't1', tag: 'a', name: 'A', state: 'open', kept_open: true, message_count: 2, folded: false, needs_owner: false, running: true, created_at: '', last_activity_at: '' },
      stretches: 2,
      tasks: [{ id: 'k1', display_id: 'T-4', title: 'Fix it', status: 'in_progress' }],
      sessions: [{ id: 's1', name: 'website UX', state: 'running' }],
      pull_requests: ['#3'],
      related: [{ topic: { id: 't2', tag: 'b', name: 'B' }, kind: 'similar', score: 0.4 }],
      summary: 'UX is ready.',
    })
    expect(d).toMatchObject({ stretches: 2, summary: 'UX is ready.', pullRequests: ['#3'] })
    expect(d?.topic.keptOpen).toBe(true)
    expect(d?.tasks[0].displayId).toBe('T-4')
    expect(d?.related[0].topic.name).toBe('B')
  })
})
