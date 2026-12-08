import { describe, expect, test } from 'bun:test'
import { askText, headline, looksLikeBrowserTest, testRuns } from './browsertests'
import type { PaneInfo, View } from './types'

function info(name: string, over: Partial<PaneInfo> = {}): PaneInfo {
  return { name, agent: null, need: 'idle', title: '', cwd: '/work/app', quiet_secs: 0, age_secs: 30, pid: 1, since_secs: 30, ...over }
}

function view(panes: Record<string, PaneInfo>, helpers: PaneInfo[] = []): View {
  return {
    layout: {
      version: 1,
      active: 's1',
      spaces: [
        { id: 's1', folder: '/work/app', active_tab: 't1', tabs: [{ id: 't1', focus: 'p1', root: { kind: 'pane', id: 'p1', folder: '/work/app' } }, { id: 't2', focus: 'p2', root: { kind: 'pane', id: 'p2', folder: '/work/app' } }] },
      ],
    },
    git: {},
    reachable: true,
    panes,
    helpers,
    home: '/home/me',
  }
}

describe('what looks like a browser test', () => {
  test('a title or starter that names the tool, as a whole word', () => {
    expect(looksLikeBrowserTest(info('x', { title: 'bunx playwright test' }))).toBe(true)
    expect(looksLikeBrowserTest(info('x', { title: 'Fix the E2E suite' }))).toBe(true)
    expect(looksLikeBrowserTest(info('x', { meta: { purpose: 'run Cypress on the PR' } }))).toBe(true)
    expect(looksLikeBrowserTest(info('x', { meta: { label: 'ekyuma conformance' } }))).toBe(true)
  })

  test('not the folder, and not words that only contain the name', () => {
    expect(looksLikeBrowserTest(info('x', { cwd: '/work/ekyuma', title: 'claude' }))).toBe(false)
    expect(looksLikeBrowserTest(info('x', { title: 'e2eshop deploy' }))).toBe(false)
    expect(looksLikeBrowserTest(info('x'))).toBe(false)
  })
})

describe('the runs found', () => {
  test('terminals and helpers that look like tests, longest running first', () => {
    const v = view(
      { p1: info('p1', { title: 'playwright test', since_secs: 40 }), p2: info('p2', { title: 'zsh' }) },
      [info('h-1', { title: 'run', age_secs: 900, meta: { purpose: 'e2e smoke', spawned_by_kind: 'ask' } }), info('h-2', { title: 'build', meta: { spawned_by_kind: 'ask' } })],
    )
    const runs = testRuns(v)
    expect(runs.map((r) => [r.kind, r.pane])).toEqual([
      ['helper', 'h-1'],
      ['terminal', 'p1'],
    ])
    expect(runs[1].space).toBe('s1')
    expect(runs[1].tab).toBe('t1')
  })

  test('none is said plainly, and a waiting run is counted', () => {
    expect(headline([])).toContain('Nothing')
    const waiting = testRuns(view({ p1: info('p1', { title: 'e2e', need: 'blocked' }), p2: info('p2', { title: 'e2e' }) }))
    expect(headline(waiting)).toBe('2 runs look like browser tests. 1 waiting for you.')
  })

  test('the question for HQ says what the person wants whether or not something runs', () => {
    expect(askText([])).toContain('run the browser tests')
    expect(askText([])).toContain('Nothing on my Mac')
  })
})
