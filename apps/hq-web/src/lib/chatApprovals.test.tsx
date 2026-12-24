import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { approvalsForThread, canAllowInline, foldOthers, needsOwnerAnswer, otherChatApprovals } from './chatApprovals'
import type { NotificationItem } from './notificationsApi'
import { ApprovalCard } from '~/components/ui/ApprovalCard'
import { ChatBubble } from '~/components/chat/ChatBubble'
import { t } from '~/strings'

const mk = (id: string, over: Partial<NotificationItem> = {}): NotificationItem => ({
  id,
  kind: 'action_needed',
  category: 'value',
  title: `Item ${id}`,
  description: 'Details here.',
  state: 'pending',
  created_at: '2026-12-13T10:00:00Z',
  actions: ['approve', 'reject'],
  metadata: {},
  chat: null,
  ...over,
})

describe('chat approvals filtering and safety', () => {
  test('approvalsForThread includes every owner-answer item with chat === threadId (dialogs, commands, skill holds)', () => {
    const dialog = mk('dlg', {
      chat: 'th-1',
      actions: ['dismiss'],
      metadata: {
        dialog: {
          session_id: 'hs-1',
          seq: 1,
          kind: 'confirm',
          question: 'Run tests?',
          command: 'cargo test',
          options: [{ id: 1, label: 'Yes' }],
          approve: { id: 1, label: 'Yes' },
          answered: false,
        },
      },
    })
    const cmd = mk('cmd', { chat: 'th-1', metadata: { extra: { source_task: 'session-command' } } })
    const notice = mk('notice', { chat: 'th-1', actions: ['dismiss'] })
    const otherThread = mk('other', { chat: 'th-2' })

    const matched = approvalsForThread([dialog, cmd, notice, otherThread], 'th-1')
    expect(matched.map((i) => i.id)).toEqual(['dlg', 'cmd'])
    expect(needsOwnerAnswer(notice)).toBe(false)
  })

  test('otherChatApprovals returns chat === null owner-answer items, oldest first', () => {
    const items = [
      mk('f1', { chat: null, created_at: '2026-12-13T10:01:00Z' }),
      mk('f2', { chat: null, created_at: '2026-12-13T10:02:00Z' }),
      mk('f3', { chat: null, created_at: '2026-12-13T10:03:00Z' }),
      mk('f4', { chat: null, created_at: '2026-12-13T10:04:00Z' }),
      mk('this-chat', { chat: 'th-1', created_at: '2026-12-13T10:00:00Z' }),
      mk('dismiss-only', { chat: null, actions: ['dismiss'] }),
    ]
    expect(otherChatApprovals(items).map((i) => i.id)).toEqual(['f1', 'f2', 'f3', 'f4'])
  })

  test('safety: a card with no summary and no tainted info never shows an inline Allow before details are opened', () => {
    const noApproval = mk('pub', { chat: null, description: 'Allow HQ to open PRs for owner/demo?' })
    const noSummaryNoTaint = mk('old-hq', {
      chat: 'th-1',
      metadata: { approval: { tool: 'web_fetch', args: { url: 'https://example.com' }, loses: false, verb: null } },
    })
    const withSummary = mk('sum', {
      chat: 'th-1',
      metadata: {
        approval: {
          tool: 'host_run',
          args: { argv: ['ls'] },
          loses: false,
          verb: null,
          summary: [{ label: 'Command', value: '$ ls' }],
          tainted: false,
        },
      },
    })

    expect(canAllowInline(noApproval)).toBe(false)
    expect(canAllowInline(noSummaryNoTaint)).toBe(false)
    expect(canAllowInline(withSummary)).toBe(true)

    const html = renderToStaticMarkup(
      createElement(ApprovalCard, {
        quoteTitle: t('approval_quote_chat'),
        inWords: noApproval.description,
        requireDetailsFirst: !canAllowInline(noApproval),
        onDecline() {},
        onAllow() {},
      }),
    )
    expect(html).toContain('data-testid="approval-details"')
    expect(html).not.toContain(t('notice_action_allow_once'))
    expect(html).toContain(t('notice_action_decline'))
  })

  test('safety: after outside text a card with no summary needs Details first, one with a summary does not', () => {
    const base = { tool: 'web_fetch', args: { url: 'https://example.com' }, loses: false, verb: null, tainted: true }
    const bare = mk('t1', { chat: 'th-1', metadata: { approval: base } })
    const explained = mk('t2', {
      chat: 'th-1',
      metadata: { approval: { ...base, summary: [{ label: 'Site', value: 'example.com' }] } },
    })
    expect(canAllowInline(bare)).toBe(false)
    expect(canAllowInline(explained)).toBe(true)
  })

  test('latest HQ reply with non-null taint shows the reviewed-safe button; clean reply does not', () => {
    const taintedHtml = renderToStaticMarkup(
      createElement(ChatBubble, {
        message: { id: 'm1', role: 'assistant', content: 'Summary.', timestamp: 1, taint: 'web_fetch', threadId: 'th-1' },
        showReviewedButton: true,
      }),
    )
    expect(taintedHtml).toContain('data-testid="reviewed-safe-btn"')
    expect(taintedHtml).toContain("I checked this, it&#x27;s safe")

    const cleanHtml = renderToStaticMarkup(
      createElement(ChatBubble, {
        message: { id: 'm2', role: 'assistant', content: 'Clean.', timestamp: 2, threadId: 'th-1' },
        showReviewedButton: true,
      }),
    )
    expect(cleanHtml).not.toContain('data-testid="reviewed-safe-btn"')

    const olderTaintedHtml = renderToStaticMarkup(
      createElement(ChatBubble, {
        message: { id: 'm3', role: 'assistant', content: 'Older.', timestamp: 3, taint: 'web_fetch', threadId: 'th-1' },
        showReviewedButton: false,
      }),
    )
    expect(olderTaintedHtml).not.toContain('data-testid="reviewed-safe-btn"')
  })
})

describe('requests that belong to no chat', () => {
  test('one is live and the rest are one line', () => {
    expect(foldOthers(['a', 'b', 'c'], false, false)).toEqual({ live: 'a', behind: ['b', 'c'] })
    expect(foldOthers(['a'], false, false)).toEqual({ live: 'a', behind: [] })
  })
  test("none is live beside this chat's own request, or while the pane shows them", () => {
    expect(foldOthers(['a', 'b'], false, true)).toEqual({ live: null, behind: ['a', 'b'] })
    expect(foldOthers(['a', 'b'], true, false)).toEqual({ live: null, behind: ['a', 'b'] })
    expect(foldOthers([], false, false)).toEqual({ live: null, behind: [] })
  })
})
