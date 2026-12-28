import { beforeEach, expect, test } from 'bun:test'
import { useHelperRunsStore } from '~/store/helperRunsStore'
import { useThreadStore } from '~/store/threadStore'
import { flushDelayMs, flushPendingDeltas, handleChatEvent } from './chatEvents'

const live = (tid: string) => useThreadStore.getState().live[tid]

beforeEach(() => {
  flushPendingDeltas()
  useThreadStore.setState({ threads: [], threadMessages: {}, live: {}, activeThreadId: null })
  // No server here: any reload the handlers start simply fails, which they must survive.
  globalThis.fetch = (() => Promise.reject(new Error('offline'))) as unknown as typeof fetch
})

test('a long stream is written to the store in a few batches, in order', () => {
  let writes = 0
  const unsubscribe = useThreadStore.subscribe(() => writes++)
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  const before = writes
  for (let i = 0; i < 5000; i++) handleChatEvent({ type: 'text_delta', thread_id: 't', content: `${i},` })
  flushPendingDeltas()
  unsubscribe()
  expect(live('t').content.startsWith('0,1,2,')).toBe(true)
  expect(live('t').content.endsWith('4999,')).toBe(true)
  expect(writes - before).toBeLessThan(5)
})

test('an event that is not a delta sees every delta before it', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'text_delta', thread_id: 't', content: 'partial answer' })
  handleChatEvent({ type: 'turn_end', thread_id: 't', message_id: 'm1', stopped: true })
  const saved = useThreadStore.getState().threadMessages.t
  expect(saved.at(-1)?.content).toBe('partial answer')
  expect(saved.at(-1)?.stopped).toBe(true)
  expect(live('t')).toBeUndefined()
})

test('a saved user message that cannot be read still leaves the reply running', () => {
  expect(() => handleChatEvent({ type: 'turn_start', thread_id: 't', user_message: 42 })).not.toThrow()
  expect(live('t')).toBeDefined()
})

test('malformed event fields never throw or blank the chat', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  expect(() => {
    handleChatEvent({ type: 'text_delta', thread_id: 't', content: { nested: true } })
    handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 7, tool_name: null, args: '{broken' })
    handleChatEvent({ type: 'tool_end', thread_id: 't', result: 12 })
    handleChatEvent({ type: 'error', thread_id: 't' })
    handleChatEvent({ type: 'thread_title', thread_id: 't', title: 5 })
  }).not.toThrow()
  flushPendingDeltas()
  expect(live('t').toolSteps.length).toBe(1)
  expect(live('t').content).toContain('Error')
})

test('a repeated tool start and endless progress do not grow the tool list without bound', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'c1', tool_name: 'bash' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'c1', tool_name: 'bash' })
  for (let i = 0; i < 1000; i++) handleChatEvent({ type: 'tool_progress', thread_id: 't', tool_call_id: 'c1', message: `${i}` })
  const [step, ...rest] = live('t').toolSteps
  expect(rest).toHaveLength(0)
  expect(step.progressMessages.length).toBeLessThanOrEqual(20)
  expect(step.progressMessages.at(-1)).toBe('999')
})

test('tool calls with no id each get their own row', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_name: 'a' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_name: 'b' })
  expect(new Set(live('t').toolSteps.map((s) => s.toolCallId)).size).toBe(2)
})

test('two chats streaming interleaved stay separate through the batching', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 'a' })
  handleChatEvent({ type: 'turn_start', thread_id: 'b' })
  handleChatEvent({ type: 'text_delta', thread_id: 'a', content: 'A1 ' })
  handleChatEvent({ type: 'text_delta', thread_id: 'b', content: 'B1 ' })
  handleChatEvent({ type: 'text_delta', thread_id: 'a', content: 'A2' })
  handleChatEvent({ type: 'turn_end', thread_id: 'b', message_id: 'mb' })
  flushPendingDeltas()
  expect(live('a').content).toBe('A1 A2')
  expect(live('b')).toBeUndefined()
  expect(useThreadStore.getState().threadMessages.b.at(-1)?.content).toBe('B1 ')
})

test('after the server says the socket lagged, running replies are flagged as incomplete', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'text_delta', thread_id: 't', content: 'so far' })
  expect(handleChatEvent({ type: 'stream_lag', skipped: 12 })).toBe(true)
  expect(live('t').gap).toBe(true)
  expect(live('t').content).toBe('so far')
})

test('step credits attach to the first tool call of their step and stay with the saved reply', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'a', tool_name: 'bash' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'b', tool_name: 'bash' })
  handleChatEvent({ type: 'step_credits', thread_id: 't', turn: 1, delta: 4 })
  handleChatEvent({ type: 'step_credits', thread_id: 't', turn: 2, delta: null })
  expect(live('t').stepCredits.map((c) => [c.toolCallId, c.delta])).toEqual([['a', 4], [undefined, null]])
  handleChatEvent({ type: 'turn_end', thread_id: 't', message_id: 'm1' })
  expect(useThreadStore.getState().threadMessages.t.at(-1)?.stepCredits?.length).toBe(2)
})

test('a rejected send removes the local copy and clears the busy turn', () => {
  useThreadStore.getState().appendMessage('t', { messageId: 'local-1', threadId: 't', role: 'user', content: 'hi', createdAt: 1 })
  useThreadStore.getState().startTurn('t')
  handleChatEvent({ type: 'chat_rejected', thread_id: 't', client_id: 'local-1', reason: 'busy', running: false })
  expect(live('t')).toBeUndefined()
  expect(useThreadStore.getState().threadMessages.t).toHaveLength(0)
})

test('a tool being prepared shows as a running step and its start fills in the arguments', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'tool_preparing', thread_id: 't', tool_call_id: 'c1', tool_name: 'vault_write_note' })
  expect(live('t').toolSteps).toHaveLength(1)
  expect(live('t').toolSteps[0].status).toBe('running')
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'c1', tool_name: 'vault_write_note', args: '{"path":"A.md"}' })
  expect(live('t').toolSteps).toHaveLength(1)
  expect(live('t').toolSteps[0].inputArgs).toEqual({ path: 'A.md' })
})

test('subagent_start, subagent_end, and spawn_subagents tool_end.helpers update helperRunsStore', () => {
  useHelperRunsStore.setState({ runsByThread: {}, loadedByThread: {}, unavailableByThread: {} })
  const run = {
    id: 'run-1',
    thread_id: 't',
    task: 't1',
    role: 'researcher',
    goal: 'Check prices',
    state: 'running',
    detached: true,
    started_at: 100,
    settled_at: null,
    result_link: null,
    result_preview: null,
    error: null,
    blocker: null,
  }
  expect(handleChatEvent({ type: 'subagent_start', thread_id: 't', run })).toBe(true)
  expect(useHelperRunsStore.getState().runsByThread.t).toHaveLength(1)
  expect(useHelperRunsStore.getState().runsByThread.t[0].state).toBe('running')

  expect(
    handleChatEvent({
      type: 'subagent_end',
      thread_id: 't',
      run_id: 'run-1',
      state: 'done',
      run: { ...run, state: 'done', settled_at: 120, result_link: 'Notebooks/Prices.md' },
    }),
  ).toBe(true)
  expect(useHelperRunsStore.getState().runsByThread.t[0].state).toBe('done')
  expect(useHelperRunsStore.getState().runsByThread.t[0].result_link).toBe('Notebooks/Prices.md')

  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'tool_start', thread_id: 't', tool_call_id: 'c2', tool_name: 'spawn_subagents' })
  handleChatEvent({
    type: 'tool_end',
    thread_id: 't',
    tool_call_id: 'c2',
    result: 'Dispatched',
    helpers: [{ ...run, id: 'run-2', role: 'coder', state: 'queued', started_at: 200 }],
  })
  expect(useHelperRunsStore.getState().runsByThread.t.map((r) => r.id)).toEqual(['run-2', 'run-1'])
})

test('another tab marking a chat private shows on this one, and opening it again clears it', () => {
  useThreadStore.setState({
    threads: [{ threadId: 't', title: 'Shop', status: 'active', createdAt: 0, updatedAt: 0, unreadCount: 0 }],
  })
  handleChatEvent({ type: 'thread_private', thread_id: 't', private: true })
  expect(useThreadStore.getState().threads[0].private).toBe(true)
  handleChatEvent({ type: 'thread_private', thread_id: 't', private: false })
  expect(useThreadStore.getState().threads[0].private).toBe(false)
  // Anything but a clear yes leaves the chat open to memory rather than closing it by accident.
  handleChatEvent({ type: 'thread_private', thread_id: 't', private: 'yes' })
  expect(useThreadStore.getState().threads[0].private).toBe(false)
})

test('a message sent while HQ works shows as waiting, then as used, and the reply keeps streaming', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'text_delta', thread_id: 't', content: 'Looking in the ' })
  handleChatEvent({ type: 'steer_accepted', thread_id: 't', client_id: 'local-9', content: 'use the other folder' })
  let list = useThreadStore.getState().threadMessages.t
  expect(list.at(-1)).toMatchObject({ messageId: 'local-9', role: 'user', content: 'use the other folder', steering: 'waiting' })
  // Another repeat of the same frame (a resend) adds nothing.
  handleChatEvent({ type: 'steer_accepted', thread_id: 't', client_id: 'local-9', content: 'use the other folder' })
  expect(useThreadStore.getState().threadMessages.t.filter((m) => m.messageId === 'local-9')).toHaveLength(1)

  handleChatEvent({
    type: 'steer_applied',
    thread_id: 't',
    client_id: 'local-9',
    user_message: { message_id: 'm9', thread_id: 't', role: 'user', content: 'use the other folder', created_at: '2026-12-11T06:00:00Z' },
  })
  list = useThreadStore.getState().threadMessages.t
  expect(list.filter((m) => m.messageId === 'local-9')).toHaveLength(0)
  expect(list.at(-1)).toMatchObject({ messageId: 'm9', content: 'use the other folder', steering: 'used' })
  // The reply was not restarted: what it wrote is still there and still live.
  expect(live('t').content).toBe('Looking in the ')

  handleChatEvent({ type: 'turn_end', thread_id: 't', message_id: 'm10' })
})

test('a waiting message that the reply never took is swapped for the saved copy when its own reply starts', () => {
  handleChatEvent({ type: 'steer_accepted', thread_id: 't2', client_id: 'local-5', content: 'one more thing' })
  handleChatEvent({
    type: 'turn_start',
    thread_id: 't2',
    client_id: 'local-5',
    user_message: { message_id: 'm5', thread_id: 't2', role: 'user', content: 'one more thing', created_at: '2026-12-11T06:00:00Z' },
  })
  const mine = useThreadStore.getState().threadMessages.t2
  expect(mine).toHaveLength(1)
  expect(mine[0].messageId).toBe('m5')
  expect(mine[0].steering).toBeUndefined()
})

test('advisor_start shows a pill; advisor_end swaps it for the advice, and the saved reply keeps it', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  handleChatEvent({ type: 'advisor_start', thread_id: 't', call_id: 'c1', advisor: 'gpt-6.1-terra', family: 'openai', lens: 'risk' })
  expect(live('t').advisorsPending).toEqual([{ callId: 'c1', advisor: 'gpt-6.1-terra', lens: 'risk' }])
  handleChatEvent({
    type: 'advisor_end', thread_id: 't', call_id: 'c1', advisor: 'gpt-6.1-terra', family: 'openai', lens: 'risk',
    verdict: 'rethink', headline: 'h', points: ['p'], blind_spots: ['b'], duration_ms: 9,
  })
  expect(live('t').advisorsPending).toEqual([])
  expect(live('t').advice).toEqual([
    { callId: 'c1', advisor: 'gpt-6.1-terra', family: 'openai', lens: 'risk', verdict: 'rethink', headline: 'h', points: ['p'], blindSpots: ['b'], durationMs: 9 },
  ])
  handleChatEvent({ type: 'text_delta', thread_id: 't', content: 'answer' })
  handleChatEvent({ type: 'turn_end', thread_id: 't', message_id: 'm1' })
  expect(useThreadStore.getState().threadMessages.t.at(-1)?.advice?.[0].verdict).toBe('rethink')
})

test('malformed advisor frames never throw', () => {
  handleChatEvent({ type: 'turn_start', thread_id: 't' })
  expect(() => {
    handleChatEvent({ type: 'advisor_start', thread_id: 't' })
    handleChatEvent({ type: 'advisor_end', thread_id: 't', call_id: 5, points: 'x' })
  }).not.toThrow()
  expect(live('t').advisorsPending).toEqual([])
})

test('a long reply is written less often than a short one', () => {
  expect(flushDelayMs(0)).toBe(60)
  expect(flushDelayMs(4_000)).toBe(60)
  expect(flushDelayMs(12_000)).toBe(120)
  expect(flushDelayMs(500_000)).toBe(300)
})
