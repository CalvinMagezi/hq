import { describe, expect, test } from 'bun:test'
import { periodStart, toMatterHit, toMessageHit } from './threadSearchApi'

describe('toMessageHit', () => {
  const snippet = [
    { text: 'The ', match: false },
    { text: 'fees', match: true },
  ]
  test('keeps the chat title, the marked snippet and where it was written', () => {
    const hit = toMessageHit({ message_id: 'm', thread_id: 't', role: 'user', snippet, created_at: '2026-11-19T10:00:00Z', thread_title: 'Fees', in_main: true, recorded_via: 'android' })
    expect(hit).toMatchObject({ messageId: 'm', threadId: 't', threadTitle: 'Fees', role: 'user', inMain: true, recordedVia: 'android' })
    expect(hit.snippet).toEqual(snippet)
    expect(hit.createdAt).toBe(Date.parse('2026-11-19T10:00:00Z'))
  })
  test('a result from an older server still reads: an earlier chat, place unknown', () => {
    const hit = toMessageHit({ message_id: 'm', thread_id: 't', role: 'assistant', snippet, created_at: '2026-11-19T10:00:00Z', thread_title: '' })
    expect(hit).toMatchObject({ inMain: false, recordedVia: '' })
  })
})

describe('toMatterHit', () => {
  test('carries the snippet and size', () => {
    const hit = toMatterHit({ fold_ref: 'f:1', thread_id: 't', thread_title: 'HQ', message_count: 12, snippet: [{ text: 'x', match: false }] })
    expect(hit).toMatchObject({ ref: 'f:1', messageCount: 12 })
  })
})

describe('periodStart', () => {
  const now = Date.parse('2026-12-01T12:00:00Z')
  test('all time sends no bound', () => {
    expect(periodStart('any', now)).toBeUndefined()
  })
  test('a period starts that many days back', () => {
    expect(periodStart('day', now)).toBe('2026-11-30T12:00:00.000Z')
    expect(periodStart('week', now)).toBe('2026-11-24T12:00:00.000Z')
    expect(periodStart('month', now)).toBe('2026-11-01T12:00:00.000Z')
  })
})
