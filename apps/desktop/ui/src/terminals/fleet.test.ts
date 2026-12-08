import { describe, expect, test } from 'bun:test'
import { fleetOf, headline, phaseOf, rowTip, shortPath, stateText } from './fleet'
import type { PaneInfo, View } from './types'

function info(name: string, over: Partial<PaneInfo> = {}): PaneInfo {
  return { name, agent: null, need: 'idle', title: '', cwd: '/home/me/code/hq', quiet_secs: 0, age_secs: 30, pid: 1, since_secs: 30, ...over }
}

function view(panes: Record<string, PaneInfo>, helpers: PaneInfo[] = []): View {
  return {
    layout: {
      version: 1,
      active: 's1',
      spaces: [
        {
          id: 's1',
          folder: '/home/me/code/hq',
          active_tab: 't1',
          tabs: [
            { id: 't1', focus: 'p1', root: { kind: 'pane', id: 'p1', folder: '/home/me/code/hq' } },
            { id: 't2', focus: 'p2', root: { kind: 'pane', id: 'p2', folder: '/home/me/code/hq' } },
          ],
        },
      ],
    },
    git: {},
    reachable: true,
    panes,
    helpers,
    home: '/home/me',
  }
}

describe('where a pane stands', () => {
  test('the host words become the person’s', () => {
    expect(phaseOf('blocked')).toBe('needs')
    expect(phaseOf('working')).toBe('working')
    expect(phaseOf('done')).toBe('finished')
    expect(phaseOf('exited')).toBe('ended')
    expect(phaseOf('idle')).toBe('idle')
    // An agent the host has no rules for is running, and nothing more is claimed: not Idle.
    expect(phaseOf('unknown')).toBe('unread')
  })

  test('the state is written in words with how long', () => {
    expect(stateText('needs', 300)).toBe('Waiting for you, 5m')
    expect(stateText('working', 5)).toBe('Working, <1m')
    expect(stateText('finished', 7200)).toBe('Finished 2h ago')
    expect(stateText('idle', 60)).toBe('Idle, 1m')
    expect(stateText('unread', 120)).toBe('Running, state not read, 2m')
  })

  test('the home folder is written as ~', () => {
    expect(shortPath('/home/me/code/hq', '/home/me')).toBe('~/code/hq')
    expect(shortPath('/home/me', '/home/me')).toBe('~')
    expect(shortPath('/srv/app', '/home/me')).toBe('/srv/app')
    expect(shortPath('/h/meow', '/h/me')).toBe('/h/meow')
    expect(shortPath('', '/home/me')).toBe('')
  })
})

describe('the fleet', () => {
  const v = view(
    {
      p1: info('p1', { agent: 'claude', need: 'blocked', since_secs: 400, title: 'fix tests' }),
      p2: info('p2', { agent: 'codex', need: 'working', since_secs: 90 }),
      p3: info('p3', { need: 'working' }),
    },
    [
      info('h-1', { agent: 'claude', need: 'working', since_secs: 900, age_secs: 1200, meta: { spawned_by_kind: 'ask', purpose: 'review the PR', label: 'PR review' } }),
      info('h-2', { agent: 'claude', need: 'done', since_secs: 20, meta: { spawned_by_kind: 'mcp' } }),
      info('h-3', { agent: 'claude', need: 'exited', since_secs: 4000, meta: { spawned_by_kind: 'ask' } }),
    ],
  )
  const f = fleetOf(v)

  test('only agents are listed, from the terminals and the helpers', () => {
    expect(f.rows.map((r) => r.key).sort()).toEqual(['helper:h-1', 'helper:h-2', 'helper:h-3', 'terminal:p1', 'terminal:p2'])
  })

  test('sections run from what needs the person to what ended, empty ones left out', () => {
    expect(f.sections.map((s) => s.phase)).toEqual(['needs', 'working', 'finished', 'ended'])
    expect(f.counts).toEqual({ needs: 1, working: 2, unread: 0, finished: 1, idle: 0, ended: 1 })
  })

  test('those working the longest come first', () => {
    expect(f.sections[1].rows.map((r) => r.key)).toEqual(['helper:h-1', 'terminal:p2'])
  })

  test('a helper says who started it and what for, a terminal says its space', () => {
    const h = f.rows.find((r) => r.key === 'helper:h-1')!
    expect(h.startedBy).toBe('Started by HQ')
    expect(h.purpose).toBe('review the PR')
    expect(h.label).toBe('PR review')
    expect(h.where).toBe('~/code/hq')
    expect(f.rows.find((r) => r.key === 'helper:h-2')!.startedBy).toBe('Started by another coding session')
    const t = f.rows.find((r) => r.key === 'terminal:p1')!
    expect(t.startedBy).toBe('In your terminals, hq')
    expect(t.space).toBe('s1')
    expect(t.tab).toBe('t1')
  })

  test('the headline counts what waits, works and finished', () => {
    expect(headline(f)).toBe('1 needs you, 2 working, 1 finished, 1 idle.')
    expect(headline(fleetOf(view({ p1: info('p1', { agent: 'claude', need: 'blocked' }), p2: info('p2', { agent: 'claude', need: 'blocked' }) })))).toBe('2 need you.')
  })

  test('nothing running is said calmly', () => {
    expect(headline(fleetOf(view({ p1: info('p1') })))).toBe('All quiet. Nothing is running on this computer.')
  })

  test('an agent is named as itself, never as another one', () => {
    const own = fleetOf(view({ p1: info('p1', { agent: 'antigravity', need: 'unknown', title: 'x' }) }))
    expect(own.sections.map((x) => x.phase)).toEqual(['unread'])
    expect(headline(own)).toBe('1 running, not read.')
    expect(rowTip(own.rows[0])).toContain('Antigravity: hq')
    expect(rowTip(own.rows[0])).toContain('Running, state not read')
  })

  test('a host that does not answer is not called calm', () => {
    expect(headline(fleetOf({ ...view({}), reachable: false }))).toBe('The terminal host is not answering, so nothing can be seen here yet.')
  })

  test('the tooltip carries the long fields the row cuts off', () => {
    const tip = rowTip(f.rows.find((r) => r.key === 'helper:h-1')!)
    expect(tip).toContain('Working, 15m')
    expect(tip).toContain('For: review the PR')
    expect(tip).toContain('Take over')
  })

  test('words a pane or starter chose are kept as plain text', () => {
    const r = fleetOf(view({}, [info('h-x', { agent: 'claude', meta: { label: '<img src=x onerror=alert(1)>', spawned_by_kind: 'ask' } })])).rows[0]
    expect(r.label).toBe('<img src=x onerror=alert(1)>')
  })
})
