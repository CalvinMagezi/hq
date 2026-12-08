import { describe, expect, test } from 'bun:test'
import { fresh, pillFor, short, type Status } from './update'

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
    expect(p?.title).toContain('terminals keep running')
  })

  test('working helpers turn the next tap into Update anyway', () => {
    const p = pillFor(st({ phase: 'ready', version: '0.9.1-main.1003' }), { ...fresh(), helpers: 2 })
    expect(p).toMatchObject({ text: '2 helpers are working · Update anyway', action: 'apply_anyway' })
    expect(pillFor(st({ phase: 'ready', version: 'v' }), { ...fresh(), helpers: 1 })?.text).toStartWith('1 helper is')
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
  const v = {
    app: 'main.1024',
    in_step: false,
    lines: [
      { what: 'App', build: 'main.1024', mark: 'same' as const, note: '' },
      { what: 'Terminal host', build: 'main.1020', mark: 'behind' as const, note: '3 open' },
    ],
  }
  test('after an update the pill says how many pieces are still behind and what changed', () => {
    const s = st({ phase: 'idle', updated: { from: 'main.1020', to: 'main.1024', changed: ['App replaced', 'hq replaced at ~/bin/hq'], failed: [] } })
    const p = pillFor(s, { ...fresh(), versions: v })
    expect(p).toMatchObject({ text: 'Updated to main.1024 · 1 still behind', kind: 'warn' })
    expect(p?.title).toContain('hq replaced at ~/bin/hq')
    expect(pillFor(s, fresh())?.text).toBe('Updated to main.1024')
  })
  test('an up to date answer opens the list', () => {
    expect(pillFor(st({ phase: 'idle' }), { ...fresh(), upToDate: true })?.action).toBe('versions')
  })
})
