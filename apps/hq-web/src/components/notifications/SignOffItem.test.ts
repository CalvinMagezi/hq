import { expect, test } from 'bun:test'
import type { NotificationItem } from '~/lib/notificationsApi'
import { signOffKind } from './SignOffItem'

const item = (source: string): NotificationItem =>
  ({ id: 'val_1', kind: 'action_needed', category: 'value', title: 't', description: '', state: 'pending', created_at: '2026-01-01T00:00:00Z', metadata: { extra: { source_task: source } }, actions: [] }) as NotificationItem

test('a desk at its cap and a pairing request are told apart from other items', () => {
  expect(signOffKind(item('desk-cap'))).toBe('desk_cap')
  expect(signOffKind(item('desktop-pairing'))).toBe('pairing')
  expect(signOffKind(item('notify_owner'))).toBeNull()
})
