import { describe, expect, test } from 'bun:test'
import { toThreadMessage, type ApiMessage } from './threadApi'
import { buildRows, latestLine, sessionWorkInfo, updateCount, workOf } from './workRows'
import { toNotice, toWorkStamp } from './workStamp'

let n = 0
const msg = (content: string, meta: Record<string, unknown> | null = null, role = 'assistant'): ReturnType<typeof toThreadMessage> =>
  toThreadMessage({ message_id: `m${++n}`, thread_id: 't', role, content, created_at: '2026-12-04T10:00:00Z', meta } as ApiMessage)
const work = (content: string, session: string, kind = 'driver_update') => msg(content, { work: { session_id: session, kind } })

describe('the work stamp', () => {
  test('reads ids and kind, and drops what names nothing', () => {
    expect(toWorkStamp({ session_id: 's1', task_id: 't1', kind: 'drive_on' })).toEqual({ sessionId: 's1', taskId: 't1', initiativeId: undefined, kind: 'drive_on' })
    expect(toWorkStamp({ kind: 'driver_update' })).toBeUndefined()
    expect(toWorkStamp('x')).toBeUndefined()
  })
  test('a kind this app does not know reads as other', () => {
    expect(toWorkStamp({ session_id: 's', kind: 'from_the_future' })?.kind).toBe('other')
  })
  test('a notice needs a kind', () => {
    expect(toNotice({ kind: 'drive_on', subject: 's1', display_id: 'T-4' })).toEqual({ kind: 'drive_on', subject: 's1', displayId: 'T-4' })
    expect(toNotice({ subject: 's1' })).toBeUndefined()
  })
})

describe('work rows', () => {
  test('consecutive lines of one session are one row', () => {
    const rows = buildRows([work('Sent to hs-claude-abc123', 's1'), work('Left it working', 's1'), work('Finished a turn', 's1')])
    expect(rows).toHaveLength(1)
    expect(rows[0].kind === 'work' && rows[0].messages).toHaveLength(3)
  })
  test('a plain exchange splits the run and keeps its own bubbles', () => {
    const rows = buildRows([work('a', 's1'), msg('Hello', null, 'user'), msg('Hi'), work('b', 's1')])
    expect(rows.map((r) => r.kind)).toEqual(['work', 'message', 'message', 'work'])
  })
  test('groups by session, else task; two sessions are two rows', () => {
    const task = msg('x', { work: { task_id: 'k1', kind: 'side' } })
    const rows = buildRows([work('a', 's1'), work('b', 's2'), task, msg('y', { work: { task_id: 'k1', kind: 'coder_result' } })])
    expect(rows.map((r) => (r.kind === 'work' ? r.key : '-'))).toEqual(['s1', 's2', 'k1'])
  })
  test('a reply, a finished task and an unknown kind stay bubbles', () => {
    const rows = buildRows([work('a', 's1', 'driver_reply'), work('b', 's1', 'task_done'), work('c', 's1', 'other')])
    expect(rows.every((r) => r.kind === 'message')).toBe(true)
  })
  test('a card that asks the owner something is never folded', () => {
    const ask = msg('Restart it?', { work: { session_id: 's1', kind: 'side' }, quick_replies: ['Yes', 'No'] })
    expect(workOf(ask)).toBeNull()
  })
  test('the drive-on line is said once per session', () => {
    const on = (s: string) => msg('HQ started driving a session for this chat', { work: { session_id: s, kind: 'drive_on' }, notice: { kind: 'drive_on', subject: s } })
    const rows = buildRows([on('s1'), work('a', 's1'), on('s1'), msg('Hello', null, 'user'), on('s1'), on('s2')])
    const count = rows.flatMap((r) => (r.kind === 'work' ? r.messages : [])).filter((m) => m.notice?.kind === 'drive_on')
    expect(count).toHaveLength(2)
    expect(count.map((m) => m.work?.sessionId)).toEqual(['s1', 's2'])
  })
  test('rows written before the stamp fall back to the driver meta and the notice', () => {
    const old = msg('Sent to hs-claude-abc123', { driver: { session_id: 's1', reason: 'update', mode: 'update' } })
    const withSteps = msg('Done.', { driver: { session_id: 's1', mode: 'drive' }, tool_steps: [{ id: 'a', name: 'vault_read' }] })
    const on = msg('HQ started driving', { notice: { kind: 'drive_on', subject: 's1' } })
    expect(workOf(old)?.key).toBe('s1')
    expect(workOf(withSteps)).toBeNull()
    expect(workOf(on)?.kind).toBe('drive_on')
  })
  test('the run merges across the join of two loaded pages', () => {
    const older = [work('a', 's1')]
    const newer = [work('b', 's1'), work('c', 's1')]
    const rows = buildRows([...older, ...newer])
    expect(rows).toHaveLength(1)
  })
  test('the count leaves out the drive-on line, and the latest line is plain and short', () => {
    const on = msg('HQ started driving', { work: { session_id: 's1', kind: 'drive_on' } })
    const a = work('**Left** [it](http://x.test) working', 's1')
    expect(updateCount([on, a])).toBe(1)
    expect(latestLine([on, a])).toBe('Left it working')
    expect(latestLine([work('x'.repeat(200), 's1')]).length).toBe(90)
  })
})

describe('what a row shows of its helper', () => {
  const sessions = [
    { id: 's1', label: 'website UX', status: 'running', agent_status: 'working' },
    { id: 's2', label: '', status: 'running', agent_status: 'done' },
  ]
  test('a working helper runs, and its label is the name', () => {
    expect(sessionWorkInfo(sessions, 's1')).toEqual({ name: 'website UX', running: true })
  })
  test('a done helper and one HQ cannot find are not drawn as running', () => {
    expect(sessionWorkInfo(sessions, 's2')).toEqual({ name: undefined, running: false })
    expect(sessionWorkInfo(sessions, 'gone')).toEqual({ running: false })
    expect(sessionWorkInfo(sessions, undefined)).toEqual({ running: false })
  })
})
