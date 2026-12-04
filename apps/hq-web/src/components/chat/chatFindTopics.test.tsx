import { afterEach, describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { parseTopic } from '~/lib/topicsApi'
import { searchThreads, toMessageHit } from '~/lib/threadSearchApi'
import { shortDateTime } from '~/lib/topicWords'
import { ChatFind } from './ChatFind'
import { TopicHit } from './ChatSearchResults'
import { TopicsUiContext } from './TopicsContext'

const noop = () => undefined
const topic = (over: Record<string, unknown> = {}) =>
  parseTopic({ id: 't1', tag: 'portfolio-launch', name: 'Portfolio launch', state: 'settled', kept_open: false, message_count: 4, folded: false, needs_owner: false, running: false, created_at: '2026-11-01T10:00:00Z', last_activity_at: '2026-11-19T10:00:00Z', settled_at: '2026-11-19T10:00:00Z', ...over })!

const realFetch = globalThis.fetch
afterEach(() => {
  globalThis.fetch = realFetch
})

describe('search across topics', () => {
  test('the field says it reaches the topics, only when topics are on', () => {
    const on = renderToStaticMarkup(createElement(TopicsUiContext.Provider, { value: { enabled: true, openTopic: noop } }, createElement(ChatFind, { onClose: noop, onOpenChat: noop })))
    expect(on).toContain('Search this chat and its topics')
    const off = renderToStaticMarkup(createElement(ChatFind, { onClose: noop, onOpenChat: noop }))
    expect(off).not.toContain('its topics')
    expect(off).toContain('Search chats')
  })

  test('a settled topic offers Bring back and Show in chat; an active one only Show in chat', () => {
    const settled = renderToStaticMarkup(createElement(TopicHit, { topic: topic(), onShow: noop, onBroughtBack: noop }))
    expect(settled).toContain('Portfolio launch')
    expect(settled).toMatch(/Settled (19 Nov|Nov 19) · 4 messages/)
    expect(settled).toContain('Bring back')
    expect(settled).toContain('Show in chat')
    const open = renderToStaticMarkup(createElement(TopicHit, { topic: topic({ state: 'open', settled_at: undefined }), onShow: noop, onBroughtBack: noop }))
    expect(open).not.toContain('Bring back')
    expect(open).toContain('Show in chat')
  })

  test('a hit keeps the topic it belongs to, and a loose one has none', () => {
    const base = { message_id: 'm1', thread_id: 'main', role: 'user', snippet: [], created_at: '2026-11-12T13:58:00Z', thread_title: 'HQ' }
    expect(toMessageHit({ ...base, topic: { id: 't1', tag: 'portfolio-launch', name: 'Portfolio launch' } }).topic?.tag).toBe('portfolio-launch')
    expect(toMessageHit(base).topic).toBeUndefined()
    expect(shortDateTime('2026-11-12T13:58:00')).toMatch(/^(12 Nov|Nov 12) 13:58$/)
  })

  test('the search asks for one topic by id, and reads the topics group; an older server has none', async () => {
    const urls: string[] = []
    globalThis.fetch = (async (input: unknown) => {
      urls.push(String(input))
      const body = urls.length === 1
        ? { matters: [], messages: [], topics: [{ id: 't1', tag: 'portfolio-launch', name: 'Portfolio launch', state: 'open', kept_open: false, message_count: 4, folded: false, needs_owner: false, running: false, created_at: '', last_activity_at: '' }, { nonsense: true }] }
        : { matters: [], messages: [] }
      return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } })
    }) as typeof fetch
    const withTopics = await searchThreads('#portfolio-launch', { topic: 't1' })
    expect(urls[0]).toContain('topic=t1')
    expect(urls[0]).toContain('q=%23portfolio-launch')
    expect(withTopics.topics.map((x) => x.id)).toEqual(['t1'])
    expect((await searchThreads('merge')).topics).toEqual([])
  })
})
