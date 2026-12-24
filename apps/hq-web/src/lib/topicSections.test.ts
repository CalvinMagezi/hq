import { describe, expect, test } from 'bun:test'
import { parseChat, parseDetail, parseTopic, type Topic } from './topicsApi'
import { isNewTopic, matchingTopics, topicOfThread, topicSections } from './topicSections'

const topic = (id: string, over: Record<string, unknown> = {}): Topic => {
  const t = parseTopic({ id, tag: id, name: id.toUpperCase(), state: 'open', last_activity_at: '2026-01-01T10:00:00Z', ...over })
  if (!t) throw new Error('fixture')
  return t
}
const chat = (over: Record<string, unknown> = {}) => ({ thread_id: 'th', running: false, needs_owner: false, ...over })

describe('a topic chat on the wire', () => {
  test('a row carries it inside, a topic page beside', () => {
    expect(topic('a', { chat: chat({ running: true }) }).chat).toEqual({ threadId: 'th', running: true, needsOwner: false, unread: false, lastReplyAt: undefined })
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

  test('keeps what waits, new answers and what HQ is working on apart, the rest newest first', () => {
    const unread = { unread: true }
    const all = [quiet, newer, working, topic('b', { chat: chat({ needs_owner: true, ...unread }) }), topic('new', { chat: chat(unread) }), topic('busy', { running: true, chat: chat(unread) }), topic('done', { state: 'settled' })]
    const out = topicSections(all)
    // Each topic is in one place only: a request comes first, and one still at work is not done answering.
    expect(tags(out.needs)).toEqual(['b'])
    expect(tags(out.unread)).toEqual(['new'])
    expect(tags(out.working)).toEqual(['working', 'busy'])
    expect(tags(out.recent)).toEqual(['newer', 'quiet'])
    expect(tags(out.settled)).toEqual(['done'])
  })
  test('a chat address of a topic\'s own thread finds the topic', () => {
    expect(topicOfThread([topic('b'), working], 'th')?.id).toBe('working')
    expect(topicOfThread([working], 'main')).toBeUndefined()
    expect(topicOfThread(undefined, 'th')).toBeUndefined()
    expect(topicOfThread([topic('b')], undefined)).toBeUndefined()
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
