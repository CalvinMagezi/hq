import { describe, expect, test } from 'bun:test'
import { toThreadMessage } from '~/lib/threadApi'
import { quotedFor } from './MessageList'

const base = { thread_id: 't', role: 'user', content: 'hi', created_at: '2026-12-02T10:00:00Z' }

describe('message marks', () => {
  test('reply-to, star and off the record come through from the server', () => {
    const m = toThreadMessage({ ...base, message_id: 'b', reply_to: 'a', starred_at: '2026-12-02T10:01:00Z', off_record: true })
    expect(m.replyTo).toBe('a')
    expect(m.starred).toBe(true)
    expect(m.offRecord).toBe(true)
    const plain = toThreadMessage({ ...base, message_id: 'c' })
    expect(plain.replyTo).toBeUndefined()
    expect(plain.starred).toBeUndefined()
    expect(plain.offRecord).toBeUndefined()
  })

  test('a reply quotes the message it answers, or says it is not loaded here', () => {
    const a = toThreadMessage({ ...base, message_id: 'a', role: 'assistant', content: 'The fees are UGX 450,000' })
    expect(quotedFor([a], 'a')).toEqual({ role: 'assistant', text: 'The fees are UGX 450,000' })
    expect(quotedFor([a], 'gone')).toEqual({ role: 'assistant', text: null })
    expect(quotedFor([a], undefined)).toBeUndefined()
  })
})
