import { describe, expect, test } from 'bun:test'
import { barCanAnswer, barKeyAction, barRequests, type BarKeyInput } from './deskBar'
import type { NotificationItem } from './notificationsApi'

function item(id: string, at: string, over: Partial<NotificationItem> = {}): NotificationItem {
  return {
    id,
    kind: 'action_needed',
    category: 'approval',
    title: `Request ${id}`,
    description: 'Wants to send a message',
    state: 'pending',
    created_at: at,
    metadata: { approval: { tool: 'send_message', args: null, loses: false, verb: null } },
    actions: ['approve', 'reject'],
    ...over,
  } as NotificationItem
}

const key = (over: Partial<BarKeyInput>): BarKeyInput => ({ key: 'Enter', inMessageBox: false, hasRequest: true, ...over })

describe('which request the bar leads with', () => {
  test('the one that has waited longest', () => {
    const rows = barRequests([item('new', '2026-12-10T10:00:00Z'), item('old', '2026-12-10T08:00:00Z')])
    expect(rows.map((r) => r.id)).toEqual(['old', 'new'])
  })
  test('an owner-only request, such as a pairing, is never the bar to answer', () => {
    expect(barCanAnswer(item('p', '2026-12-10T08:00:00Z', { owner_only: true }))).toBe(false)
  })
  test('a request that is not a plain yes or no stays out', () => {
    expect(barCanAnswer(item('n', '2026-12-10T08:00:00Z', { actions: ['dismiss'] }))).toBe(false)
    expect(barCanAnswer(item('d', '2026-12-10T08:00:00Z', { state: 'approved' }))).toBe(false)
  })
})

describe('keys in the bar', () => {
  test('Enter on the request gives the safe answer', () => {
    expect(barKeyAction(key({}))).toBe('safe')
  })
  test('Enter never allows; only Cmd or Ctrl Enter does', () => {
    expect(barKeyAction(key({}))).not.toBe('allow')
    expect(barKeyAction(key({ metaKey: true }))).toBe('allow')
  })
  test('Enter in the message box is the box own, never an answer', () => {
    expect(barKeyAction(key({ inMessageBox: true }))).toBe('ignore')
  })
  test('Enter with no request does nothing', () => {
    expect(barKeyAction(key({ hasRequest: false }))).toBe('ignore')
  })
  test('Enter on a focused button presses that button', () => {
    expect(barKeyAction(key({ targetHandlesOwnEnter: true }))).toBe('ignore')
  })
  test('Tab from the request moves to the message box', () => {
    expect(barKeyAction(key({ key: 'Tab' }))).toBe('to-message')
    expect(barKeyAction(key({ key: 'Tab', inMessageBox: true }))).toBe('ignore')
  })
  test('Esc hides, and a busy answer ignores Enter', () => {
    expect(barKeyAction(key({ key: 'Escape', inMessageBox: true }))).toBe('hide')
    expect(barKeyAction(key({ busy: true }))).toBe('ignore')
  })
})
