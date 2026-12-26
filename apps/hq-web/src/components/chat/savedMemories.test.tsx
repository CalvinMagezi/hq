import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ChangeLine, SAVED_LINE_DAYS, SavedMemories, savedLineWanted } from './SavedMemories'
import { toThreadMessage } from '~/lib/threadApi'

const draw = () => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(SavedMemories, { turn: 'm-1', at: Date.now() })))

describe('SavedMemories', () => {
  test('draws nothing until the server says HQ saved something', () => {
    // The first paint has no answer yet: no line and no button that could do nothing.
    expect(draw()).toBe('')
  })

  test('an old reply is not asked about', () => {
    const now = Date.parse('2026-12-07T12:00:00Z')
    expect(savedLineWanted(now - 60_000, now)).toBe(true)
    expect(savedLineWanted(now - (SAVED_LINE_DAYS + 1) * 86_400_000, now)).toBe(false)
  })
})

describe('a note that may replace an older one', () => {
  test('names both and leaves the choice to the owner', () => {
    const line = createElement(ChangeLine, { change: { new_id: 2, old_id: 1, new: 'Delivery is Friday', old: 'Delivery is Thursday' } })
    const html = renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, line))
    expect(html).toContain('Delivery is Friday')
    expect(html).toContain('Delivery is Thursday')
    expect(html).toContain('>Replace</button>')
    expect(html).toContain('>Keep both</button>')
  })
})

describe('a reply naming its turn', () => {
  const reply = (meta: unknown) =>
    toThreadMessage({ message_id: 'r-1', thread_id: 't', role: 'assistant', content: 'Done.', created_at: '2026-12-07T10:00:00Z', meta: meta as never })

  test('keeps the owner message id', () => {
    expect(reply({ turn: ' m-1 ' }).turn).toBe('m-1')
  })

  test('drops anything that is not a message id', () => {
    expect(reply({ turn: 7 }).turn).toBeUndefined()
    expect(reply({ turn: '  ' }).turn).toBeUndefined()
    expect(reply(null).turn).toBeUndefined()
  })
})
