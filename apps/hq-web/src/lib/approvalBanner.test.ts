import { describe, expect, test } from 'bun:test'
import { bannerCanAllow, bannerHiddenOn, bannerLine, bannerRequests } from './approvalBanner'
import { barCanAnswer } from './deskBar'
import type { NotificationItem, ReachWord } from './notificationsApi'

function item(id: string, at: string, app: ReachWord | null, over: Partial<NotificationItem> = {}): NotificationItem {
  return {
    id,
    kind: 'action_needed',
    category: 'approval',
    title: `Request ${id}`,
    description: 'Wants to do a thing',
    state: 'pending',
    created_at: at,
    metadata: { approval: { tool: 'task_delete', args: null, loses: true, verb: 'delete' } },
    actions: ['approve', 'reject'],
    ...(app ? { reach: { places: { app, bar: app }, line: `Delete a task. Task: ${id}` } } : {}),
    ...over,
  } as NotificationItem
}

describe('where the approval banner shows', () => {
  test('not where the approvals are already in front of the owner', () => {
    for (const path of ['/chat', '/chat/abc', '/inbox', '/inbox/val_1', '/bar', '/notifications']) expect(bannerHiddenOn(path)).toBe(true)
  })
  test('on every other page', () => {
    for (const path of ['/notes', '/helpers', '/tasks/1', '/settings/devices', '/vault']) expect(bannerHiddenOn(path)).toBe(false)
  })
})

describe('what the banner leads with', () => {
  test('only plain approvals HQ gave a reach, the oldest first', () => {
    const rows = bannerRequests([
      item('new', '2026-12-21T10:00:00Z', 'allow'),
      item('old', '2026-12-21T08:00:00Z', 'decline'),
      item('legacy', '2026-12-21T07:00:00Z', null),
      item('done', '2026-12-21T06:00:00Z', 'allow', { state: 'approved' }),
    ])
    expect(rows.map((r) => r.id)).toEqual(['old', 'new'])
  })
  test('Allow sits on the banner only when HQ said the app may offer it', () => {
    expect(bannerCanAllow(item('a', '2026-12-21T10:00:00Z', 'allow'))).toBe(true)
    expect(bannerCanAllow(item('b', '2026-12-21T10:00:00Z', 'decline'))).toBe(false)
    expect(bannerCanAllow(item('c', '2026-12-21T10:00:00Z', null))).toBe(false)
  })
  test('it shows HQ line of the whole request', () => {
    expect(bannerLine(item('a', '2026-12-21T10:00:00Z', 'allow'))).toBe('Delete a task. Task: a')
    expect(bannerLine(item('b', '2026-12-21T10:00:00Z', null))).toBe('Request b')
  })
})

describe('the desk bar follows the same word', () => {
  test('a connection request the old rule left out is answerable when HQ says so', () => {
    expect(barCanAnswer(item('p', '2026-12-21T10:00:00Z', 'allow', { owner_only: true }))).toBe(true)
  })
  test('what HQ would only let be declined is not led with', () => {
    expect(barCanAnswer(item('p', '2026-12-21T10:00:00Z', 'decline'))).toBe(false)
  })
})
