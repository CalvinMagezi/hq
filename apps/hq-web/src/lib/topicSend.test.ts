import { describe, expect, test } from 'bun:test'
import { sendMode, topicChatFrame } from './topicSend'
import { toFromTopics, toThreadMessage, type ApiMessage } from './threadApi'
import { REF, message } from './topicsFixtures'

describe('sending from a topic', () => {
  test('the chat frame goes to the main chat with the topic on it', () => {
    const f = topicChatFrame({ content: 'Hello', threadId: 'main', topicId: 't-site', clientId: 'local-1' })
    expect(f).toMatchObject({ type: 'chat', content: 'Hello', thread_id: 'main', topic: 't-site', client_id: 'local-1', attachments: [] })
  })
  test('it goes at once when the chat is free and waits while HQ replies or the link is down', () => {
    expect(sendMode(true, false)).toBe('now')
    expect(sendMode(true, true)).toBe('wait')
    expect(sendMode(false, false)).toBe('wait')
  })
  test('a queued message keeps its topic (the outbox payload and the frame it sends)', async () => {
    const src = await Bun.file(`${import.meta.dir}/../components/chat/useChatOutbox.ts`).text()
    expect(src).toContain('topic?: string')
    expect(src).toContain('topic: payload.topic')
    expect(src).toContain('{ content, topic }')
  })
})

describe('From chips data', () => {
  test('a reply names the topics it drew on; a bad entry is dropped', () => {
    expect(toFromTopics([REF.laptop, { id: 'x' }, 7])).toEqual([REF.laptop])
    expect(toFromTopics('x')).toBeUndefined()
    expect(toFromTopics([])).toBeUndefined()
    const m = toThreadMessage(message('a', 'assistant', 'ok', 14, 9, { meta: { from_topics: [REF.laptop] } }) as ApiMessage)
    expect(m.fromTopics).toEqual([REF.laptop])
  })
})
