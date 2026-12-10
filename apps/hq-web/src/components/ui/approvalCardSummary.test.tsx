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
