import { describe, expect, test } from 'bun:test'
import { parseChat, parseDetail, parseTopic, type Topic } from './topicsApi'
import { stripTopics, topicSections } from './topicStrip'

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

describe('the strip', () => {
  const quiet = topic('quiet', { chat: chat() })
  const newer = topic('newer', { chat: chat({ last_reply_at: '2026-01-02T10:00:00Z' }) })
  const working = topic('working', { chat: chat({ running: true }) })
  const waiting = topic('waiting', { chat: chat({ needs_owner: true }) })

  test('puts what waits on the owner first, then what runs, then the newest', () => {
    expect(stripTopics([quiet, newer, working, waiting], undefined).map((t) => [t.tag, t.needs, t.running])).toEqual([
      ['waiting', true, false],
      ['working', false, true],
      ['newer', false, false],
      ['quiet', false, false],
    ])
  })
  test('always holds the open topic, even past the limit or before it has a chat', () => {
    expect(stripTopics([waiting, working, quiet], { id: 'quiet', tag: 'quiet', name: 'QUIET' }, 2).map((t) => t.tag)).toEqual(['waiting', 'quiet'])
    expect(stripTopics([], { id: 'new', tag: 'new', name: 'New' }).map((t) => t.tag)).toEqual(['new'])
  })
})

describe('the topics list', () => {
  test('groups running and waiting, recent and settled, taking the chat state from the chat list', () => {
    const all = [topic('a'), topic('b'), topic('done', { state: 'settled' })]
    const out = topicSections(all, [topic('b', { chat: chat({ needs_owner: true }) })])
    expect(out.running.map((t) => t.tag)).toEqual(['b'])
    expect(out.recent.map((t) => t.tag)).toEqual(['a'])
    expect(out.settled.map((t) => t.tag)).toEqual(['done'])
  })
})
