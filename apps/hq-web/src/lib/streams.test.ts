import { beforeEach, describe, expect, test } from 'bun:test'
import { sendState } from '~/components/chat/ChatComposer'
import { useThreadStore } from '~/store/threadStore'
import { handleChatEvent } from './chatEvents'
import { toStreamMark } from './streams'

const message = (id: string, role: string, content: string, meta?: unknown) => ({
  message_id: id,
  thread_id: 'main',
  role,
  content,
  created_at: '2026-01-01T00:00:00Z',
  meta,
})

const list = () => useThreadStore.getState().threadMessages.main ?? []

describe('a job beside the chat', () => {
  beforeEach(() => useThreadStore.setState({ threadMessages: {}, live: {}, threads: [] }))

  test('its card lands on the sent message and the running reply goes on', () => {
    const store = useThreadStore.getState()
    store.startTurn('main')
    store.appendContent('main', 'still working')
    store.appendMessage('main', { messageId: 'local-1', threadId: 'main', role: 'user', content: 'Book the van', createdAt: 1 })
    const mark = { thread_id: 's1', title: 'Book the van', status: 'running' }
    handleChatEvent({ type: 'stream_update', thread_id: 'main', stream_thread_id: 's1', message_id: 'm1', title: 'Book the van', status: 'running', client_id: 'local-1', user_message: message('m1', 'user', 'Book the van', { stream: mark }) })
    expect(list()).toHaveLength(1)
    expect(list()[0]).toMatchObject({ messageId: 'm1', stream: { threadId: 's1', status: 'running' } })
    expect(useThreadStore.getState().live.main.content).toBe('still working')
  })

  test('its answer is added once and the card says it is done', () => {
    useThreadStore.getState().appendMessage('main', { messageId: 'm1', threadId: 'main', role: 'user', content: 'Book the van', createdAt: 1 })
    const reply = message('a1', 'assistant', 'Booked.', { stream: { thread_id: 's1', title: 'Book the van', status: 'done' } })
    const ended = { type: 'stream_update', thread_id: 'main', stream_thread_id: 's1', message_id: 'm1', title: 'Book the van', status: 'done', reply: reply }
    handleChatEvent(ended)
    handleChatEvent(ended)
    expect(list().map((m) => m.messageId)).toEqual(['m1', 'a1'])
    expect(list()[0].stream?.status).toBe('done')
    expect(list()[1].stream?.threadId).toBe('s1')
  })

  test('a job HQ split off keeps its card as it moves on', () => {
    const line = message('h1', 'assistant', 'Split off to run beside this: Price the tents', { stream: { thread_id: 's2', title: 'Price the tents', status: 'running', started: true } })
    const frame = { type: 'stream_update', thread_id: 'main', stream_thread_id: 's2', message_id: 'h1', title: 'Price the tents' }
    handleChatEvent({ ...frame, status: 'running', reply: line })
    handleChatEvent({ ...frame, status: 'done' })
    expect(list()).toHaveLength(1)
    expect(list()[0].stream).toMatchObject({ status: 'done', started: true })
  })

  test('a mark that names no chat or no known state is not a job', () => {
    expect(toStreamMark({ thread_id: '', status: 'done' })).toBeUndefined()
    expect(toStreamMark({ thread_id: 's1', status: 'lost' })).toBeUndefined()
    expect(toStreamMark('s1')).toBeUndefined()
  })

  test('a send for a new job goes while a reply runs, files and all', () => {
    const base = { connected: true, running: true, canQueue: false, plain: false, blocked: false, hasContent: true }
    expect(sendState({ ...base, beside: true })).toEqual({ queueing: false, canSend: true })
    expect(sendState(base).canSend).toBe(false)
    expect(sendState({ ...base, beside: true, blocked: true }).canSend).toBe(false)
  })
})
