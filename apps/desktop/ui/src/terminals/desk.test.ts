import { expect, test } from 'bun:test'
import { endDeskCopy, floorLine, formatDeskChanges, MAX_CHANGE_ROWS, paneEdge, paneHeaderData } from './desk'
import { agentRows } from './format'
import type { Node, Tab, View } from './types'

const pane = (id: string): Node => ({ kind: 'pane', id, folder: '/Users/you/code/project-one' })

test('floorLine counts terminals and lists only menu keys', () => {
  expect(floorLine(pane('p1'))).toBe('1 terminal. Cmd D splits right, Shift Cmd D splits down')
  expect(floorLine({ kind: 'split', id: 'x1', dir: 'right', ratio: 0.5, a: pane('p1'), b: pane('p2') })).toBe(
    '2 terminals side by side. Cmd D splits right, Shift Cmd D splits down, Option Cmd Right next pane',
  )
  expect(floorLine({ kind: 'split', id: 'x1', dir: 'down', ratio: 0.5, a: pane('p1'), b: pane('p2') })).toBe(
    '2 terminals stacked. Cmd D splits right, Shift Cmd D splits down, Option Cmd Right next pane',
  )
  const three: Node = {
    kind: 'split',
    id: 'x1',
    dir: 'right',
    ratio: 0.5,
    a: pane('p1'),
    b: { kind: 'split', id: 'x2', dir: 'down', ratio: 0.5, a: pane('p2'), b: pane('p3') },
  }
  expect(floorLine(three)).toBe('3 terminals. Cmd D splits right, Shift Cmd D splits down, Option Cmd Right next pane')
})

test('paneEdge maps working, blocked and everything else', () => {
  expect(paneEdge('working')).toBe('working')
  expect(paneEdge('blocked')).toBe('waiting')
  expect(paneEdge('idle')).toBe('idle')
  expect(paneEdge('done')).toBe('idle')
  expect(paneEdge('unknown')).toBe('idle')
  expect(paneEdge(undefined)).toBe('idle')
})

test('floorLine counts the whole floor when it has more tabs than the one on show', () => {
  expect(floorLine(pane('p1'), 3)).toBe('3 terminals. Cmd D splits right, Shift Cmd D splits down')
  expect(floorLine({ kind: 'split', id: 'x1', dir: 'right', ratio: 0.5, a: pane('p1'), b: pane('p2') }, 5)).toBe('5 terminals. Cmd D splits right, Shift Cmd D splits down, Option Cmd Right next pane')
})

test('paneHeaderData matches the sidebar label for agents and falls back to the tab label', () => {
  const tab: Tab = {
    id: 't1',
    name: 'Shell',
    focus: 'p1',
    root: { kind: 'split', id: 'x1', dir: 'right', ratio: 0.5, a: pane('p1'), b: pane('p2') },
  }
  const view: View = {
    home: '/Users/you',
    reachable: true,
    git: {},
    layout: {
      version: 1,
      active: 's1',
      spaces: [{ id: 's1', folder: '/Users/you/code/project-one', active_tab: 't1', tabs: [tab] }],
    },
    panes: {
      p1: { name: 'p1', agent: 'claude', need: 'working', title: 'Fix login', cwd: '/Users/you/code/project-one', quiet_secs: 1, age_secs: 60, pid: 1, since_secs: 60 },
      p2: { name: 'p2', agent: null, need: 'idle', title: '', cwd: '/Users/you/code/project-one', quiet_secs: 1, age_secs: 60, pid: 2, since_secs: 60 },
    },
  }
  const rows = agentRows(view)
  expect(paneHeaderData(view, tab, 'p1', rows)).toEqual({ agent: 'claude', label: 'project-one', edge: 'working' })
  expect(paneHeaderData(view, tab, 'p2', rows)).toEqual({ agent: null, label: 'Shell', edge: 'idle' })
})

test('endDeskCopy names the desk and the agent', () => {
  expect(endDeskCopy('project-one · Fix login', 'claude')).toEqual({
    title: 'End project-one · Fix login?',
    body: 'Claude Code stops now. What it changed on disk stays.',
  })
  expect(endDeskCopy('Tests', 'codex')).toEqual({
    title: 'End Tests?',
    body: 'Codex stops now. What it changed on disk stays.',
  })
})

test('formatDeskChanges handles empty, singular, plural, capped and truncated lists', () => {
  expect(formatDeskChanges({ files: [], truncated: false, total: 0 })).toEqual({
    summary: 'Nothing in its folder is uncommitted.',
    rows: [],
    more: null,
  })
  const makeFile = (i: number) => ({ path: `src/f${i}.rs`, added: i, removed: 0, untracked: false })
  expect(formatDeskChanges({ files: [makeFile(1)], truncated: false, total: 1 }).summary).toBe(
    'Its folder keeps 1 changed file that is not committed.',
  )
  const eight = Array.from({ length: 8 }, (_, i) => makeFile(i + 1))
  const capped = formatDeskChanges({ files: eight, truncated: false, total: 8 })
  expect(capped.summary).toBe('Its folder keeps 8 changed files that are not committed.')
  expect(capped.rows).toHaveLength(MAX_CHANGE_ROWS)
  expect(capped.more).toBe('and 2 more')

  const truncated = formatDeskChanges({ files: eight, truncated: true, total: 250 })
  expect(truncated.summary).toBe('Its folder keeps 250 changed files that are not committed.')
  expect(truncated.rows).toHaveLength(MAX_CHANGE_ROWS)
  expect(truncated.more).toBe('and 244 more')
})
