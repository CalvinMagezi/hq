import { describe, expect, test } from 'bun:test'
import { alsoWaitingOf, awayOf, isTrouble, needsOf } from './inboxSections'
import type { NotificationItem } from './notificationsApi'
import { useHQStore } from '~/store/hqStore'

const item = (id: string, over: Partial<NotificationItem> = {}): NotificationItem => ({
  id, kind: 'action_needed', category: 'x', title: id, description: '', state: 'pending',
  created_at: '2026-11-17T10:00:00Z', metadata: {}, actions: ['approve', 'reject'], section: 'needs', ...over,
})

describe('the first screen', () => {
  test('a sign-in comes first, then a reminder, then the request that has waited longest', () => {
    const list = [
      item('late', { created_at: '2026-11-17T12:00:00Z' }),
      item('early', { created_at: '2026-11-17T08:00:00Z' }),
      item('ring', { kind: 'value_item', actions: ['done', 'snooze'] }),
      item('signin', { metadata: { sign_in: { device_id: 'd' } } }),
      item('quiet', { section: 'quiet' }),
      item('done', { state: 'approved' }),
    ]
    expect(needsOf(list).map((n) => n.id)).toEqual(['signin', 'ring', 'early', 'late'])
    expect(alsoWaitingOf(list).map((n) => n.id)).toEqual(['quiet'])
  })

  test('results not seen yet, newest first', () => {
    const news = (id: string, at: string, read?: boolean) => item(id, { kind: 'value_item', section: 'away', created_at: at, read })
    const list = [news('old', '2026-11-17T08:00:00Z'), news('new', '2026-11-17T09:00:00Z'), news('seen', '2026-11-17T10:00:00Z', true)]
    expect(awayOf(list).map((n) => n.id)).toEqual(['new', 'old'])
  })

  test('trouble is not drawn with a tick', () => {
    expect(isTrouble('Backup failed')).toBe(true)
    expect(isTrouble('Disk is low')).toBe(true)
    expect(isTrouble('Follow-up sent')).toBe(false)
  })

  test('reading a result takes it off the count for the dot, once', () => {
    const news = item('n', { kind: 'value_item', section: 'away' })
    useHQStore.setState({ notifications: [news, item('a')], awayCount: 1 })
    useHQStore.getState().markNotificationRead('n')
    useHQStore.getState().markNotificationRead('n')
    useHQStore.getState().markNotificationRead('a')
    expect(useHQStore.getState().awayCount).toBe(0)
    useHQStore.setState({ notifications: [], awayCount: 0 })
  })
})
