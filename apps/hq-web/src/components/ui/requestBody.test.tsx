import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { ApprovalCard } from './ApprovalCard'
import type { RequestMail, RequestView } from '~/lib/notificationsApi'

const noop = () => {}

const mail = (over: Partial<RequestMail> = {}): RequestMail => ({
  kind: 'send',
  to: ['sam@example.com'],
  cc: ['ada@example.com'],
  bcc: ['bo@example.com'],
  subject: 'Progress',
  body: 'Hello Sam',
  formatted: false,
  attachments: ['summary.pdf'],
  quotes_original: false,
  adds_signature: false,
  also: [],
  ...over,
})

const card = (request: RequestView, defaultOpen = false) =>
  renderToStaticMarkup(
    createElement(ApprovalCard, {
      request,
      exact: 'the exact words',
      quoteTitle: 'What it will run',
      defaultOpen,
      onAllow: noop,
      onDecline: noop,
    }),
  )

describe('a request laid out to be read', () => {
  test('a closed card shows every recipient, the subject, the message and what is attached', () => {
    const html = card({ does: 'send an email in Zoho', who: 'Claude', mail: mail() })
    for (const text of ['sam@example.com', 'ada@example.com', 'bo@example.com', 'Progress', 'Hello Sam', 'summary.pdf']) {
      expect(html).toContain(text)
    }
    expect(html).toContain('Allow once')
    expect(html).toContain('Claude needs your OK')
  })

  test('a long message is read before it can be allowed', () => {
    const body = `${'A line of the report.\n'.repeat(80)}The last line.`
    const view = { does: 'send an email in Zoho', who: 'Claude', mail: mail({ body }) }
    const closed = card(view)
    expect(closed).not.toContain('The last line.')
    expect(closed).not.toContain('Allow once')
    expect(closed).toContain('data-testid="approval-review"')
    const open = card(view, true)
    expect(open).toContain('The last line.')
    expect(open).toContain('Allow once')
    expect(open).toContain('the exact words')
  })

  test('a reply says which email it answers, or that HQ has not seen it', () => {
    const known = card({
      does: 'reply to an email in Zoho',
      mail: mail({ kind: 'reply', to: [], subject: undefined, original: { id: '1', from: 'pa@example.com', subject: 'Farm' } }),
    })
    expect(known).toContain('“Farm” from pa@example.com')
    expect(known).not.toContain('No subject')
    const unseen = card({ does: 'reply to an email in Zoho', mail: mail({ kind: 'reply', to: [], original: { id: '2' } }) })
    expect(unseen).toContain('HQ has not seen')
    expect(unseen).toContain('Whoever wrote the email')
  })

  test('a file in the vault can be opened, and is not listed twice', () => {
    const html = card({
      does: 'send an email in Zoho',
      mail: mail(),
      files: [{ name: 'summary.pdf', path: 'Reports/summary.pdf' }],
    })
    expect(html).toContain('Open summary.pdf')
    expect(html).not.toContain('HQ cannot open these')
  })
})
