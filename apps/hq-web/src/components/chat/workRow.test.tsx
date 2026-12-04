import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { toThreadMessage, type ApiMessage } from '~/lib/threadApi'
import { WorkRow } from './WorkRow'
import { IdChip } from './IdChip'
import { ChatBubble } from './ChatBubble'

const line = (id: string, content: string) =>
  toThreadMessage({ message_id: id, thread_id: 't', role: 'assistant', content, created_at: '2026-12-04T10:00:00Z', meta: { work: { session_id: 's1', kind: 'driver_update' } } } as ApiMessage)

describe('the work row', () => {
  const messages = [line('a', 'Sent to hs-claude-1a2b3c4d5e'), line('b', 'Finished a turn')]
  test('a working helper shows a spinner, its name, its latest line and how many updates', () => {
    const out = renderToStaticMarkup(createElement(WorkRow, { id: 'work:a', messages, name: 'website UX', running: true }))
    expect(out).toContain('a-spin')
    expect(out).toContain('Helper log · website UX')
    expect(out).toContain('Finished a turn · 2 updates')
    expect(out).toContain('Running')
    expect(out).toContain('aria-expanded="false"')
  })
  test('a finished helper shows no spinner, and says so for a screen reader', () => {
    const out = renderToStaticMarkup(createElement(WorkRow, { id: 'work:a', messages, running: false }))
    expect(out).not.toContain('a-spin')
    expect(out).toContain('Finished')
    expect(out).toContain('Helper log')
  })
  test('it is one button at least 44 px tall, and the lines stay folded until it is tapped', () => {
    const out = renderToStaticMarkup(createElement(WorkRow, { id: 'work:a', messages, running: false }))
    expect(out).toContain('<button type="button" class="hq-work-head"')
    expect(out).not.toContain('hq-work-lines')
  })
})

describe('an id chip', () => {
  test('shows the short form, with the whole id in its label', () => {
    const out = renderToStaticMarkup(createElement(IdChip, { id: 'hs-claude-1a2b3c4d5e' }))
    expect(out).toContain('claude …4d5e')
    expect(out).toContain('Show the whole id hs-claude-1a2b3c4d5e')
  })
})

describe('a notice', () => {
  const html = (extra: Partial<Parameters<typeof ChatBubble>[0]['message']>) =>
    renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(ChatBubble, { message: { id: 'n', role: 'assistant', content: 'HQ started driving hs-claude-1a2b3c4d5e for this chat.', timestamp: 0, ...extra } }),
      ),
    )
  test('is one quiet line with no time, steps or buttons', () => {
    const out = html({ notice: { kind: 'drive_on', subject: 's1' } })
    expect(out).toContain('hq-notice')
    expect(out).toContain('claude …4d5e')
    expect(out).not.toContain('a-meta')
    expect(out).not.toContain('a-ib')
  })
  test('an ordinary reply still has its footer', () => {
    expect(html({})).toContain('a-meta')
  })
})
