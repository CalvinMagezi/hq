import { afterEach, describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { CLIENT_HEADER, CLIENT_HEADER_VALUE, HqHttpError } from '~/lib/hqAuth'
import { markThreadReviewed } from '~/lib/notificationsApi'
import { setUnlockToken, UNLOCK_HEADER } from '~/lib/unlockToken'
import { t } from '~/strings'
import { ChatBubble } from './ChatBubble'
import { ReviewedSafeButton, submitReviewedSafe } from './ReviewedSafeButton'

const realFetch = globalThis.fetch

afterEach(() => {
  globalThis.fetch = realFetch
  setUnlockToken(null)
})

describe('markThreadReviewed and ReviewedSafeButton', () => {
  test('sends X-HQ-Client: web, X-HQ-Unlock when unlocked, and JSON body { through }', async () => {
    const calls: { url: string; method: string; headers: Headers; body: string | null }[] = []
    globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      calls.push({
        url: String(input),
        method: init?.method ?? 'GET',
        headers: new Headers(init?.headers),
        body: typeof init?.body === 'string' ? init.body : null,
      })
      return new Response(JSON.stringify({ reviewed: 2 }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    setUnlockToken('unlock-pin-token')
    const res = await markThreadReviewed('th-1/a', 'msg-42')

    expect(res).toEqual({ reviewed: 2 })
    expect(calls).toHaveLength(1)
    expect(calls[0].url).toBe('/api/chat/threads/th-1%2Fa/reviewed')
    expect(calls[0].method).toBe('POST')
    expect(calls[0].headers.get(CLIENT_HEADER)).toBe(CLIENT_HEADER_VALUE)
    expect(calls[0].headers.get(UNLOCK_HEADER)).toBe('unlock-pin-token')
    expect(calls[0].headers.get('Content-Type')).toBe('application/json')
    expect(JSON.parse(calls[0].body ?? '')).toEqual({ through: 'msg-42' })
  })

  test('on 409 refreshes the thread and says the chat changed, check again', async () => {
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ error: 'the chat changed since you looked; nothing was marked' }), {
        status: 409,
        headers: { 'Content-Type': 'application/json' },
      })) as typeof fetch

    const refreshed: string[] = []
    const outcome = await submitReviewedSafe('th-1', 'msg-old', {
      refresh: async (tid) => {
        refreshed.push(tid)
      },
    })

    expect(refreshed).toEqual(['th-1'])
    expect(outcome).toEqual({ kind: 'changed', message: t('chat_reviewed_changed') })
    expect(outcome.kind === 'changed' && outcome.message.toLowerCase()).toContain('changed')
    expect(outcome.kind === 'changed' && outcome.message.toLowerCase()).toContain('check again')
  })

  test('markThreadReviewed rejects with HqHttpError(409) on conflict', async () => {
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ error: 'conflict' }), {
        status: 409,
        headers: { 'Content-Type': 'application/json' },
      })) as typeof fetch

    let caught: unknown = null
    try {
      await markThreadReviewed('th-1', 'msg-old')
    } catch (e) {
      caught = e
    }
    expect(caught).toBeInstanceOf(HqHttpError)
    expect((caught as HqHttpError).status).toBe(409)
  })

  test('button is not offered while a reply is streaming or when through is empty', () => {
    const streamingHtml = renderToStaticMarkup(
      createElement(ReviewedSafeButton, { threadId: 'th-1', through: 'msg-1', streaming: true }),
    )
    expect(streamingHtml).toBe('')

    const emptyThroughHtml = renderToStaticMarkup(
      createElement(ReviewedSafeButton, { threadId: 'th-1', through: '' }),
    )
    expect(emptyThroughHtml).toBe('')

    const liveBubbleHtml = renderToStaticMarkup(
      createElement(ChatBubble, {
        message: { id: 'm1', role: 'assistant', content: 'Streaming...', timestamp: 1, taint: 'web_fetch', threadId: 'th-1' },
        live: true,
        showReviewedButton: true,
        reviewedThrough: 'm1',
      }),
    )
    expect(liveBubbleHtml).not.toContain('data-testid="reviewed-safe-btn"')

    const readyHtml = renderToStaticMarkup(
      createElement(ReviewedSafeButton, { threadId: 'th-1', through: 'msg-1', streaming: false }),
    )
    expect(readyHtml).toContain('data-testid="reviewed-safe-btn"')
  })
})
