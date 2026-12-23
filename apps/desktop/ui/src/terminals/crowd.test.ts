import { describe, expect, test } from 'bun:test'
import { crowded } from './crowd'
import type { Need, PaneInfo, View } from './types'

const info = (name: string, need: Need, cwd: string, agent: string | null = 'claude', meta?: Record<string, string>): PaneInfo => ({
  name,
  agent,
  need,
  title: '',
  cwd,
  quiet_secs: 0,
  age_secs: 0,
  pid: 1,
  since_secs: 0,
  meta,
})

const pane = (id: string) => ({ kind: 'pane' as const, id, folder: '/w/app' })
const space = (id: string, folder: string, panes: string[]) => ({
  id,
  folder,
  active_tab: `t-${id}`,
  tabs: [{ id: `t-${id}`, root: pane(panes[0]), focus: panes[0] }].concat(panes.slice(1).map((p) => ({ id: `t-${p}`, root: pane(p), focus: p }))),
})
const view = (spaces: ReturnType<typeof space>[], panes: PaneInfo[], helpers: PaneInfo[] = []): View => ({
  layout: { version: 1, spaces },
  git: {},
  reachable: true,
  panes: Object.fromEntries(panes.map((p) => [p.name, p])),
  helpers,
  home: '/home',
})

describe('crowded', () => {
  test('two agents in one folder, one of them working, mark the space', () => {
    const v = view([space('s1', '/w/app', ['p1', 'p2'])], [info('p1', 'working', '/w/app'), info('p2', 'idle', '/w/app', 'codex')])
    const found = crowded(v)
    expect(found.get('s1')).toEqual(['Claude Code in app', 'Codex in app'])
  })

  test('a helper in the same folder counts, and is named', () => {
    const v = view([space('s1', '/w/app', ['p1'])], [info('p1', 'idle', '/w/app')], [info('h1', 'working', '/w/app/', null, { label: 'Fix flaky test' })])
    expect(crowded(v).get('s1')).toEqual(['Claude Code in app', 'HQ’s helper Fix flaky test'])
  })

  test('agents that are all idle, or alone, or in other folders, mark nothing', () => {
    expect(crowded(view([space('s1', '/w/app', ['p1', 'p2'])], [info('p1', 'idle', '/w/app'), info('p2', 'idle', '/w/app')])).size).toBe(0)
    expect(crowded(view([space('s1', '/w/app', ['p1'])], [info('p1', 'working', '/w/app')])).size).toBe(0)
    expect(crowded(view([space('s1', '/w/app', ['p1', 'p2'])], [info('p1', 'working', '/w/app'), info('p2', 'working', '/w/other')])).size).toBe(0)
  })

  test('a shell that runs no agent, and an agent that ended, are not counted', () => {
    const v = view([space('s1', '/w/app', ['p1', 'p2', 'p3'])], [info('p1', 'working', '/w/app'), info('p2', 'unknown', '/w/app', null), info('p3', 'exited', '/w/app')])
    expect(crowded(v).size).toBe(0)
  })

  test('two spaces on one folder are both marked', () => {
    const v = view([space('s1', '/w/app', ['p1']), space('s2', '/w/app', ['p2'])], [info('p1', 'working', '/w/app'), info('p2', 'working', '/w/app')])
    expect([...crowded(v).keys()].sort()).toEqual(['s1', 's2'])
  })
})
