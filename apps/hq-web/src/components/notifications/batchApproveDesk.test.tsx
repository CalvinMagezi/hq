import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { isBatchable, type NotificationItem } from '~/lib/notificationsApi'
import { BatchApproveDesk } from './BatchApproveDesk'

const card = (id: string, over: Partial<NotificationItem> = {}): NotificationItem => ({
  id,
  kind: 'action_needed',
  category: 'value',
  title: 'HQ wants to run git_commit',
  description: 'Approve to let it run once.',
  state: 'pending',
  created_at: new Date().toISOString(),
  metadata: { approval: { tool: 'git_commit', args: {}, loses: false, verb: null, summary: [{ label: 'Message', value: 'Fix typo' }] } },
  actions: ['approve', 'reject'],
  notice_words: { label: 'Save a commit', tier: 'R1', batch: true },
  ...over,
})

const html = (items: NotificationItem[]) => renderToStaticMarkup(createElement(BatchApproveDesk, { items, onDone: () => {} }))

describe('Approve all (low risk)', () => {
  test('two low-risk approvals get one button and a list', () => {
    const out = html([card('a'), card('b')])
    expect(out).toContain('data-testid="batch-approve"')
    expect(out).toContain('Approve all 2 (low risk)')
    expect(out).toContain('Save a commit: Fix typo')
  })

  test('one low-risk approval is just its own card', () => {
    expect(html([card('a')])).toBe('')
  })

  test('a card the server did not mark, or one that is not a plain approval, is never counted', () => {
    const r2 = card('c', { notice_words: { label: 'Merge pull requests', tier: 'R2', batch: false } })
    const old = card('d', { notice_words: undefined })
    const dialog = card('e', { metadata: { dialog: { session_id: 's', seq: 1, kind: 'command', question: null, command: 'ls', options: [], approve: { id: 1, label: null }, answered: false } } })
    const update = card('f', { kind: 'value_item', actions: ['dismiss'] })
    for (const n of [r2, old, dialog, update]) expect(isBatchable(n)).toBe(false)
    expect(html([card('a'), r2, old, dialog, update])).toBe('')
  })

  test('the apps never batch more than the server takes', () => {
    const many = Array.from({ length: 40 }, (_, i) => card(`m${i}`))
    expect(html(many)).toContain('Approve all 25 (low risk)')
  })
})
