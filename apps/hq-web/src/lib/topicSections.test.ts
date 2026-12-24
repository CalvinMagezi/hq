import { describe, expect, test } from 'bun:test'
import { parseChat, parseDetail, parseTopic, type Topic } from './topicsApi'
import { isNewTopic, matchingTopics, topicSections } from './topicSections'

const topic = (id: string, over: Record<string, unknown> = {}): Topic => {
  const t = parseTopic({ id, tag: id, name: id.toUpperCase(), state: 'open', last_activity_at: '2026-01-01T10:00:00Z', ...over })
  if (!t) throw new Error('fixture')
  return t
}
const chat = (over: Record<string, unknown> = {}) => ({ thread_id: 'th', running: false, needs_owner: false, ...over })

describe('a topic chat on the wire', () => {
  test('a row carries it inside, a topic page beside', () => {
    expect(topic('a', { chat: chat({ running: true }) }).chat).toEqual({ threadId: 'th', running: true, needsOwner: false, lastReplyAt: undefined })
    const detail = parseDetail({ topic: { id: 'a', tag: 'a', name: 'A' }, chat: chat() })
    expect(detail?.topic.chat?.threadId).toBe('th')
  })
  test('no chat, or one without a thread, is no chat', () => {
    expect(parseChat(undefined)).toBeUndefined()
    expect(parseChat({ running: true })).toBeUndefined()
    expect(topic('a').chat).toBeUndefined()
  })
})

describe('the topics list', () => {
  const quiet = topic('quiet', { chat: chat() })
  const newer = topic('newer', { chat: chat({ last_reply_at: '2026-01-02T10:00:00Z' }) })
  const working = topic('working', { chat: chat({ running: true }) })
  const tags = (list: Topic[]) => list.map((t) => t.tag)

  test('keeps what waits apart from what HQ is working on, the rest newest first, taking the chat state from the chat list', () => {
    const all = [quiet, newer, working, topic('b'), topic('done', { state: 'settled' })]
    const out = topicSections(all, [topic('b', { chat: chat({ needs_owner: true }) })])
    expect(tags(out.needs)).toEqual(['b'])
    expect(tags(out.working)).toEqual(['working'])
    expect(tags(out.recent)).toEqual(['newer', 'quiet'])
    expect(tags(out.settled)).toEqual(['done'])
  })
  test('a search looks at the name, the tag and where it stands', () => {
    const all = [topic('farm'), topic('house', { line: 'Waiting for the Farm quote' }), topic('other')]
    expect(tags(matchingTopics(all, ' #FARM '))).toEqual(['farm', 'house'])
    expect(matchingTopics(all, '  ')).toEqual(all)
  })
  test('a topic is new for a day', () => {
    const now = Date.parse('2026-01-02T12:00:00Z')
    expect(isNewTopic(topic('a', { created_at: '2026-01-02T06:00:00+03:00' }), now)).toBe(true)
    expect(isNewTopic(topic('a', { created_at: '2026-01-01T11:00:00Z' }), now)).toBe(false)
    expect(isNewTopic(topic('a'), now)).toBe(false)
  })
})
