import { describe, expect, test } from 'bun:test'
import { askText, fresh, movedText, pillFor, short, type Status } from './update'

const base = { build: 'main.1000', error: null, checked_at: 1, updated: null }
const st = (over: Partial<Status> & Pick<Status, 'phase'>): Status => ({ ...base, ...over } as Status)

describe('the Update control', () => {
  test('nothing to say means nothing shown', () => {
    expect(pillFor(st({ phase: 'idle' }), fresh())).toBeNull()
    expect(pillFor(st({ phase: 'off', reason: 'not in Applications' }), fresh())).toBeNull()
  })

  test('a staged update is one tap, named by its short build', () => {
    const p = pillFor(st({ phase: 'ready', version: '0.9.1-main.1003' }), fresh())
    expect(p).toMatchObject({ text: 'Update to main.1003', action: 'apply', kind: 'ready' })
    expect(p?.title).toContain('each agent resumes')
  })

  test('working helpers turn the next tap into Install when they finish', () => {
    const p = pillFor(st({ phase: 'ready', version: '0.9.1-main.1003' }), { ...fresh(), helpers: 2 })
    expect(p).toMatchObject({ text: '2 sessions are working · Install when they finish', action: 'when_idle' })
    expect(pillFor(st({ phase: 'ready', version: 'v' }), { ...fresh(), helpers: 1 })?.text).toStartWith('1 session is')
  })

  test('a waiting install says so, and a click stops the wait', () => {
    const p = pillFor(st({ phase: 'ready', version: '0.9.1-main.1003', when_idle: true }), { ...fresh(), helpers: 2 })
    expect(p).toMatchObject({ text: 'main.1003 installs when every session finishes', action: 'cancel_idle' })
  })

  test('a download in the background says so and cannot be tapped', () => {
    expect(pillFor(st({ phase: 'downloading', version: '0.9.1-main.1003' }), fresh())).toMatchObject({ text: 'Downloading main.1003…', action: 'none' })
  })

  test('after an update it says which build this is, until dismissed', () => {
    const s = st({ phase: 'idle', updated: { from: 'main.1000', to: 'main.1003' } })
    expect(pillFor(s, fresh())).toMatchObject({ text: 'Updated to main.1003', action: 'seen' })
  })

  test('a failed try stays on the Update button as its reason', () => {
    const p = pillFor(st({ phase: 'ready', version: '0.9.1-main.1003', error: 'cannot move AgentHQ.app aside' }), fresh())
    expect(p?.title).toContain('cannot move')
  })

  test('Check for Updates answers even when there is nothing new', () => {
    const up = { ...fresh(), upToDate: true }
    expect(pillFor(st({ phase: 'idle' }), up)?.text).toBe('Up to date (main.1000)')
    expect(pillFor(st({ phase: 'idle', error: 'HTTP 503' }), up)?.text).toBe('Could not check')
    expect(pillFor(st({ phase: 'off', reason: 'HQ_DESKTOP_NO_UPDATE is set' }), up)?.title).toContain('HQ_DESKTOP_NO_UPDATE')
  })

  test('short names', () => {
    expect(short('0.9.1-main.1003')).toBe('main.1003')
    expect(short('something else')).toBe('something else')
  })
})

describe('what each piece runs', () => {
  const line = (what: string, mark: 'same' | 'behind' | 'waiting', extra = {}) => ({ what, build: 'main.1024', mark, note: '', ...extra })
  const waitingOnly = {
    app: 'main.1032',
    in_step: false,
    behind: 0,
    waiting: 1,
    lines: [line('App', 'same'), line('Terminal host', 'waiting', { note: '5 terminals are open in it.', action: 'restart_terminal_host', open: 5 })],
  }
  const updated = st({ phase: 'idle', updated: { from: 'main.1020', to: 'main.1032', changed: ['App replaced', 'hq replaced at ~/bin/hq'], failed: [] } })

  test('a piece that waits on purpose is a quiet note, not a warning', () => {
    const p = pillFor(updated, { ...fresh(), versions: waitingOnly })
    expect(p).toMatchObject({ text: 'Updated to main.1032 · terminal host catches up later', kind: 'note' })
    expect(p?.title).toContain('hq replaced at ~/bin/hq')
    expect(pillFor(updated, fresh())?.text).toBe('Updated to main.1032')
  })

  test('a piece that needs fixing is a warning that says how many', () => {
    const v = { ...waitingOnly, behind: 1, waiting: 0, lines: [line('hq at ~/bin/hq', 'behind')] }
    expect(pillFor(updated, { ...fresh(), versions: v })).toMatchObject({ text: 'Updated to main.1032 · 1 to fix', kind: 'warn' })
  })

  test('an up to date answer opens the list', () => {
    expect(pillFor(st({ phase: 'idle' }), { ...fresh(), upToDate: true })?.action).toBe('versions')
  })

  test('the question for HQ names what is behind and forbids a restart without asking', () => {
    const q = askText(waitingOnly)
    expect(q).toContain('updated to main.1032')
    expect(q).toContain('- Terminal host: main.1024 (waiting). 5 terminals are open in it.')
    expect(q).toContain('Do not restart anything without asking me')
  })
})

describe('the move of the terminal host', () => {
  test('says how many terminals are back and which agents resumed', () => {
    expect(movedText({ ended: 5, restored: 5, resumed: ['t1', 't2'], failed: [] })).toBe('5 terminals are back, 2 agents resumed where they left off.')
    expect(movedText({ ended: 1, restored: 1, resumed: [], failed: [] })).toBe('1 terminal is back.')
  })
  test('names what could not be resumed', () => {
    expect(movedText({ ended: 1, restored: 1, resumed: [], failed: ['t1: claude was not resumed'] })).toContain('Not resumed: t1')
  })
})
