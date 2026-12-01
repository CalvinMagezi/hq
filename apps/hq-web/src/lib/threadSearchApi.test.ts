import { describe, expect, test } from 'bun:test'
import { highlightParts, periodStart, snippetAround, toMessageHit } from './threadSearchApi'

describe('highlightParts', () => {
  test('wraps each search word, ignoring case', () => {
    expect(highlightParts('The Fees are due', 'fees due')).toEqual([
      { text: 'The ', match: false },
      { text: 'Fees', match: true },
      { text: ' are ', match: false },
      { text: 'due', match: true },
    ])
  })
  test('treats regex characters in the query as plain text', () => {
    expect(highlightParts('cost (UGX) rose', '(ugx)')).toEqual([
      { text: 'cost ', match: false },
      { text: '(UGX)', match: true },
      { text: ' rose', match: false },
    ])
  })
  test('a query with nothing searchable leaves the text whole', () => {
    expect(highlightParts('hello', ' a ')).toEqual([{ text: 'hello', match: false }])
  })
})

describe('snippetAround', () => {
  test('a short message is shown whole, whitespace flattened', () => {
    expect(snippetAround('a\n  b', 'b')).toBe('a b')
  })
  test('a long message is cut around the first match', () => {
    const text = `${'x '.repeat(200)}needle ${'y '.repeat(200)}`
    const s = snippetAround(text, 'needle', 60)
    expect(s).toContain('needle')
    expect(s.startsWith('…')).toBe(true)
    expect(s.endsWith('…')).toBe(true)
    expect(s.length).toBeLessThanOrEqual(62)
  })
  test('no match falls back to the start', () => {
    const s = snippetAround('z '.repeat(200), 'nothing', 40)
    expect(s.startsWith('…')).toBe(false)
    expect(s.endsWith('…')).toBe(true)
  })
})

describe('toMessageHit', () => {
  test('keeps the chat title and reads the time', () => {
    const hit = toMessageHit({ message_id: 'm', thread_id: 't', role: 'user', content: 'hi', created_at: '2026-11-19T10:00:00Z', thread_title: 'Fees' })
    expect(hit).toMatchObject({ messageId: 'm', threadId: 't', threadTitle: 'Fees', role: 'user' })
    expect(hit.createdAt).toBe(Date.parse('2026-11-19T10:00:00Z'))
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
