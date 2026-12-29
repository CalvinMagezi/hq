import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { ApprovalCard } from './ApprovalCard'

const noop = () => {}
const longArg = 'x'.repeat(900)

describe('approval card summary', () => {
  test('a summary is shown in full, with the whole call under Details and both answers on the card', () => {
    const html = renderToStaticMarkup(
      createElement(ApprovalCard, {
        quoteTitle: 'What HQ wants to run',
        tool: 'host_run',
        args: { host: 'laptop', cwd: '/w', argv: ['git', 'push'], note: longArg },
        summary: [
          { label: 'Computer', value: 'laptop' },
          { label: 'Command', value: '$ git push' },
        ],
        defaultOpen: true,
        onDecline: noop,
        onAllow: noop,
      }),
    )
    expect(html).toContain('data-testid="approval-summary"')
    expect(html).toContain('$ git push')
    expect(html).toContain('data-testid="approval-details"')
    // Details holds the call uncut, so nothing the owner approves is hidden behind a cut.
    expect(html).toContain(longArg)
    expect(html).not.toContain('data-testid="approval-quote"')
    expect(html).toContain('Decline')
    expect(html).toContain('Allow once')
  })

  test('a closed card shows three facts and Allow, and keeps the exact request out of sight', () => {
    const rows = ['A', 'B', 'C', 'D', 'E'].map((label) => ({ label, value: `v${label}` }))
    const html = renderToStaticMarkup(
      createElement(ApprovalCard, { quoteTitle: 'q', tool: 'x', args: { a: 1 }, summary: rows, onDecline: noop, onAllow: noop }),
    )
    expect(html).toContain('vC')
    expect(html).not.toContain('vD')
    expect(html).toContain('2 more details')
    expect(html).not.toContain('data-testid="approval-details"')
    expect(html).toContain('Allow once')
    expect(html).toContain('data-testid="approval-toggle"')
    expect(html).not.toContain('data-testid="approval-also-allow"')
  })

  test('what a command does reads as words, and a long command of reads is shortened only while closed', () => {
    const summary = [
      { label: 'What it does', value: 'Reads notes.md.', prose: true },
      { label: 'Command', value: '$ cat notes.md', clip: true },
    ]
    const card = (defaultOpen: boolean) =>
      renderToStaticMarkup(
        createElement(ApprovalCard, { quoteTitle: 'q', tool: 'host_run', args: {}, summary, defaultOpen, onDecline: noop, onAllow: noop }),
      )
    expect(card(false)).toContain('<span class="whitespace-pre-wrap break-words">Reads notes.md.</span>')
    expect(card(false)).toContain('line-clamp-4')
    expect(card(true)).not.toContain('line-clamp-4')
  })

  test('a card that must be read first offers Review, then allow, and no Allow until it is opened', () => {
    const rows = [{ label: 'Url', value: 'https://a.example' }]
    const closed = renderToStaticMarkup(
      createElement(ApprovalCard, {
        quoteTitle: 'q', tool: 'x', args: {}, summary: rows, requireDetailsFirst: true, readReason: 'outside_text',
        alsoAllow: createElement('b', { id: 'extra' }), onDecline: noop, onAllow: noop,
      }),
    )
    expect(closed).toContain('data-testid="approval-review"')
    expect(closed).toContain('data-testid="approval-read-first"')
    expect(closed).not.toContain('Allow once')
    expect(closed).not.toContain('id="extra"')
    const open = renderToStaticMarkup(
      createElement(ApprovalCard, {
        quoteTitle: 'q', tool: 'x', args: {}, summary: rows, requireDetailsFirst: true, readReason: 'outside_text',
        defaultOpen: true, alsoAllow: createElement('b', { id: 'extra' }), onDecline: noop, onAllow: noop,
      }),
    )
    expect(open).toContain('Allow once')
    expect(open).toContain('id="extra"')
    expect(open).not.toContain('data-testid="approval-review"')
  })

  test('without a summary a long call is cut on the card and whole under Details', () => {
    const html = renderToStaticMarkup(
      createElement(ApprovalCard, {
        quoteTitle: 'What HQ wants to run',
        tool: 'web_fetch',
        args: { url: longArg },
        onDecline: noop,
        onAllow: noop,
      }),
    )
    expect(html).not.toContain('data-testid="approval-summary"')
    expect(html).toContain('data-testid="approval-quote"')
    expect(html).toContain('data-testid="approval-details"')
    expect(html).toContain(longArg)
  })

  test('a short call has no Details', () => {
    const html = renderToStaticMarkup(
      createElement(ApprovalCard, { quoteTitle: 'q', tool: 'web_fetch', args: { url: 'https://a.example' }, onDecline: noop, onAllow: noop }),
    )
    expect(html).not.toContain('data-testid="approval-details"')
  })
})
