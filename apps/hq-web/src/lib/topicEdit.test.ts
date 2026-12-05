import { describe, expect, test } from 'bun:test'
import { dropLine, rejectionWords } from './topicEdit'

const ref = (name: string) => ({ id: name, tag: name.toLowerCase(), name })

describe('the edit guard words', () => {
  test('say how many later messages go and from which topics', () => {
    expect(dropLine({ messages: 1, topics: [ref('Supplier quote')] })).toBe('This also removes 1 later message that belongs to Supplier quote.')
    expect(dropLine({ messages: 5, topics: [ref('A'), ref('B')] })).toBe('This also removes 5 later messages that belong to A and B.')
    expect(dropLine({ messages: 5, topics: [ref('A'), ref('B'), ref('C')] })).toBe('This also removes 5 later messages that belong to A, B and C.')
    expect(dropLine({ messages: 2, topics: [] })).toBe('This also removes 2 later messages that belong to topics.')
  })
  test('the server refusals get sentences; any other reason is left as written', () => {
    expect(rejectionWords('edit_blocked_by_topics')).toBe('Edit and regenerate are off for messages that belong to a topic.')
    expect(rejectionWords('edit_drops_topic_messages')).toContain('Edit again to confirm')
    expect(rejectionWords('The message was not sent')).toBe('The message was not sent')
  })
})
