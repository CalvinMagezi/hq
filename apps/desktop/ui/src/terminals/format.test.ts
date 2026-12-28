import { describe, expect, test } from 'bun:test'
import { branchTip, agentsText, untilNextMinute, spaceNeed, shellQuote, listsKey, agentRows, helperGroups, tabNeed, initial, rowLabel, clock, distance, dotColor, elapsed, folderName, groups, spaceTitle, showsBranch, tabLabel, wholePath, workingText } from './format'
import type { GitInfo, PaneInfo, View } from './types'

const info = (over: Partial<PaneInfo>): PaneInfo => ({ name: 't1', agent: 'claude', need: 'idle', title: '', cwd: '/w', quiet_secs: 0, age_secs: 0, pid: 1, since_secs: 0, ...over })

describe('the sidebar words', () => {
  test('elapsed time is the short form the old sidebar used', () => {
    expect(elapsed(5)).toBe('<1m')
    expect(elapsed(120)).toBe('2m')
    expect(elapsed(41 * 60)).toBe('41m')
    expect(elapsed(3600)).toBe('1h')
    expect(elapsed(26 * 3600)).toBe('1d')
  })

  test('the clock has two digits each, 24 hours', () => {
    expect(clock(new Date(2026, 11, 7, 9, 5))).toBe('09:05')
    expect(clock(new Date(2026, 11, 7, 22, 48))).toBe('22:48')
  })

  test('a space is called by its name, else its folder', () => {
    expect(folderName('/Users/me/Documents')).toBe('Documents')
    expect(folderName('/')).toBe('/')
    expect(spaceTitle({ id: 's1', folder: '/a/hq-oss', tabs: [], active_tab: '' })).toBe('hq-oss')
    expect(spaceTitle({ id: 's1', name: 'Work', folder: '/a/hq-oss', tabs: [], active_tab: '' })).toBe('Work')
  })

  test('a collapsed space shows one letter', () => {
    expect(initial('example-monorepo')).toBe('E')
    expect(initial('~/docs')).toBe('D')
    expect(initial('7up')).toBe('7')
    expect(initial('///')).toBe('·')
  })

  test('how far from upstream: behind first, nothing when level', () => {
    expect(distance({ branch: 'main', ahead: 0, behind: 29 })).toBe('↓29')
    expect(distance({ branch: 'main', ahead: 1, behind: 0 })).toBe('↑1')
    expect(distance({ branch: 'main', ahead: 2, behind: 3 })).toBe('↓3 ↑2')
    expect(distance({ branch: 'main', ahead: 0, behind: 0 })).toBe('')
    expect(distance(undefined)).toBe('')
  })

  test('a space keeps one colour, and neighbours differ', () => {
    expect(dotColor('s3')).toBe(dotColor('s3'))
    expect(dotColor('s3')).not.toBe(dotColor('s4'))
    expect(dotColor('weird')).toMatch(/^#/)
  })

  test('a tab is named by the person, else by its pane, else by the shell', () => {
    const tab = { id: 'b1', root: { kind: 'pane' as const, id: 't1', folder: '/w' }, focus: 't1' }
    expect(tabLabel({ ...tab, name: 'Deploy' }, info({ title: 'x' }))).toBe('Deploy')
    expect(tabLabel(tab, info({ title: ' Fix the build ' }))).toBe('Fix the build')
    expect(tabLabel(tab, info({ title: '', agent: null }))).toBe('zsh')
    expect(tabLabel(tab, info({ title: '' }))).toBe('Claude Code')
    expect(tabLabel(tab, undefined)).toBe('zsh')
    expect(tabLabel(tab, info({ title: '✳ Fix the build' }))).toBe('Fix the build')
    expect(tabLabel(tab, info({ title: '⠂ Fix the build' }))).toBe('Fix the build')
    expect(tabLabel(tab, info({ cwd: '/w/hq/docs' }), '/w/hq')).toBe('docs')
    expect(tabLabel(tab, info({ cwd: '/w/hq', agent: null }), '/w/hq')).toBe('zsh')
  })
})

describe('the Agents list', () => {
  const pane = (id: string) => ({ kind: 'pane' as const, id, folder: '/w' })
  const view: View = {
    home: '/h',
    reachable: true,
    git: {},
    layout: {
      version: 1,
      spaces: [
        { id: 's1', folder: '/w/hq', active_tab: 'b1', tabs: [{ id: 'b1', root: { kind: 'split', id: 'x1', dir: 'right', ratio: 0.5, a: pane('t1'), b: pane('t2') }, focus: 't1' }] },
        { id: 's2', folder: '/w/docs', active_tab: 'b2', tabs: [{ id: 'b2', root: pane('t3'), focus: 't3' }] },
      ],
    },
    panes: {
      t1: info({ name: 't1', need: 'working', title: 'Fix the build', age_secs: 9999, since_secs: 600 }),
      t2: info({ name: 't2', agent: null, need: 'unknown' }),
      t3: info({ name: 't3', need: 'idle', since_secs: 30 }),
    },
  }

  test('only panes with an agent are listed, each with where it lives', () => {
    const rows = agentRows(view)
    expect(rows.map((r) => r.pane)).toEqual(['t1', 't3'])
    expect(rows[0]).toMatchObject({ space: 's1', tab: 'b1', label: 'hq', secs: 600 })
    expect(rows[1].label).toBe('docs')
  })

  test('a space with two agents tells them apart by what each is doing', () => {
    expect(rowLabel('hq', 'Fix the build', true)).toBe('Fix the build · hq')
    expect(rowLabel('hq', '✳ Fix the build', true)).toBe('Fix the build · hq')
    expect(rowLabel('hq', '  ', true)).toBe('hq')
    expect(rowLabel('hq', 'Fix the build', false)).toBe('hq')
    const two: View = { ...view, panes: { ...view.panes, t2: info({ name: 't2', need: 'idle', title: 'Write docs' }) } }
    expect(agentRows(two).map((r) => r.label)).toEqual(['Fix the build · hq', 'Write docs · hq', 'docs'])
  })

  test('blocked comes first, then working, then idle, longest first', () => {
    const row = (pane: string, need: PaneInfo['need'], secs: number) => ({ pane, space: 's', tab: 'b', label: pane, agent: 'claude', need, secs })
    const g = groups([row('a', 'idle', 5), row('b', 'working', 10), row('c', 'blocked', 1), row('d', 'working', 99), row('e', 'done', 50), row('f', 'unknown', 70)])
    expect(g.blocked.map((r) => r.pane)).toEqual(['c'])
    expect(g.working.map((r) => r.pane)).toEqual(['d', 'b'])
    expect(g.idle.map((r) => r.pane)).toEqual(['e', 'a'])
    // An agent the host cannot read is not idle.
    expect(g.unread.map((r) => r.pane)).toEqual(['f'])
  })

  test('each row carries the agent the host read, so the mark can be its own', () => {
    const mixed: View = { ...view, panes: { ...view.panes, t1: info({ name: 't1', agent: 'antigravity', need: 'working' }), t3: info({ name: 't3', agent: 'codex', need: 'idle' }) } }
    expect(agentRows(mixed).map((r) => r.agent)).toEqual(['antigravity', 'codex'])
  })

  test('the lists are only rebuilt when something a person can see changes', () => {
    const a = agentRows(view)
    const tick = a.map((r) => ({ ...r, secs: r.secs + 2 }))
    expect(listsKey(tick, [])).toBe(listsKey(a, []))
    const minute = a.map((r) => ({ ...r, secs: r.secs + 61 }))
    expect(listsKey(minute, [])).not.toBe(listsKey(a, []))
    const turned = a.map((r, i) => (i === 0 ? { ...r, need: 'blocked' as const } : r))
    expect(listsKey(turned, [])).not.toBe(listsKey(a, []))
    const swapped = a.map((r, i) => (i === 0 ? { ...r, agent: 'agy' } : r))
    expect(listsKey(swapped, [])).not.toBe(listsKey(a, []))
    const hs = [info({ name: 'h1', agent: 'agy', age_secs: 70, quiet_secs: 1 })]
    expect(listsKey(a, [{ ...hs[0], quiet_secs: 9, age_secs: 72 }])).toBe(listsKey(a, hs))
  })

  test('the status line counts working agents and says nothing when none', () => {
    const rows = agentRows(view)
    expect(workingText(rows)).toBe('1 working')
    expect(workingText([])).toBe('')
  })
})

describe('the mark on a space', () => {
  const row = (space: string, need: PaneInfo['need']) => ({ pane: 'p', space, tab: 't', label: 'l', need, secs: 0, agent: 'claude' })
  test('a space shows what its agents ask: needs you over working over nothing', () => {
    const rows = [row('s1', 'working'), row('s1', 'blocked'), row('s2', 'working'), row('s3', 'idle'), row('s3', 'done')]
    expect(spaceNeed(rows, 's1')).toBe('blocked')
    expect(spaceNeed(rows, 's2')).toBe('working')
    expect(spaceNeed(rows, 's3')).toBeUndefined()
    expect(spaceNeed(rows, 'none')).toBeUndefined()
  })
})

describe('the branch in a space', () => {
  const git = (over: Partial<GitInfo>): GitInfo => ({ branch: 'main', ahead: 0, behind: 0, upstream: 'origin/main', ...over })
  test('the row says how far apart, and `gone` when the upstream was deleted', () => {
    expect(distance(git({ ahead: 1, behind: 29 }))).toBe('↓29 ↑1')
    expect(distance(git({ gone: true, ahead: 2 }))).toBe('gone')
    expect(distance(git({}))).toBe('')
  })
  test('the tooltip names the upstream and that the counts are from the last fetch', () => {
    expect(branchTip(git({ behind: 29, ahead: 1 }))).toBe('Branch main: 29 behind origin/main, 1 ahead of origin/main (as of the last fetch)')
    expect(branchTip(git({}))).toBe('Branch main, level with origin/main')
    expect(branchTip(git({ upstream: null }))).toBe('Branch main (no upstream)')
    expect(branchTip(git({ upstream: 'origin/topic', gone: true }))).toContain('origin/topic was deleted')
    expect(branchTip(git({ branch: null }))).toBe('')
    expect(branchTip(undefined)).toBe('')
  })
})

describe('the clock', () => {
  test('it looks again just after the minute changes', () => {
    expect(untilNextMinute(0)).toBe(60_050)
    expect(untilNextMinute(59_000)).toBe(1_050)
    expect(untilNextMinute(119_999)).toBe(51)
  })
})

describe('wholePath', () => {
  test('a whole path typed after the starting ~/ replaces it', () => {
    expect(wholePath('~/~/code')).toBe('~/code')
    expect(wholePath('~//Users/me/code')).toBe('/Users/me/code')
  })
  test('a path under the home folder is left alone', () => {
    expect(wholePath('~/')).toBe('~/')
    expect(wholePath('~/Documents/hq')).toBe('~/Documents/hq')
    expect(wholePath('/tmp')).toBe('/tmp')
  })
})

describe('helpers by who started them', () => {
  const h = (name: string, meta: Record<string, string>, over: Partial<PaneInfo> = {}) => info({ name, meta, ...over })

  test('they are grouped by starter, with a helper started by a helper under its starter', () => {
    const groups = helperGroups([
      h('a1', { spawned_by_kind: 'ask', label: 'Review the PR' }, { need: 'blocked' }),
      h('a2', { spawned_by_kind: 'user', purpose: 'code' }),
      h('a3', { spawned_by_kind: 'mcp', spawned_by: 'a1' }, { title: 'child work' }),
      h('a4', { spawned_by_kind: 'mcp', spawned_by: 'gone-session-id' }),
      h('a5', {}),
      h('a6', { spawned_by_kind: 'ask' }),
    ])
    // Nobody types helpers into existence: what HQ starts for the owner is HQ's, so no group says "you".
    expect(groups.map((g) => g.title)).toEqual(['Started by HQ', 'Started by Review the PR', 'Started by gone-ses', 'Unknown starter'])
    expect(groups[0].rows.map((r) => r.name)).toEqual(['a1', 'a2', 'a6'])
    expect(helperGroups([h('p', { harness: 'work-profile' })])[0].rows[0].harness).toBe('work-profile')
    expect(groups[0].rows[0].label).toBe('Review the PR')
    expect(groups[1].rows[0].label).toBe('child work')
    expect(groups[2].rows[0].label).toBe('a4')
    expect(groups[0].rows[1].purpose).toBe('code')
  })

  test('another coding session over MCP, and a claude.ai connector, are named as such', () => {
    const groups = helperGroups([
      h('b1', { spawned_by_kind: 'mcp' }),
      h('b2', { spawned_by_kind: 'connector' }),
      h('b3', { spawned_by_kind: 'stack' }),
      h('b4', { spawned_by_kind: 'something-new' }),
    ])
    expect(groups.map((g) => g.title)).toEqual(['Started by another coding session', 'Started from a Claude connector', 'Started by HQ', 'Unknown starter'])
  })

  test('no group ever says you started a helper', () => {
    const kinds = ['user', 'ask', 'mcp', 'connector', 'stack', '', 'other']
    for (const kind of kinds) {
      const titles = helperGroups([h('c1', kind ? { spawned_by_kind: kind } : {})]).map((g) => g.title)
      expect(titles.join(' ')).not.toMatch(/\byou\b/i)
    }
  })

  test('no helpers, no groups', () => {
    expect(helperGroups([])).toEqual([])
  })
})

describe('the mark on a tab', () => {
  const row = (tab: string, need: PaneInfo['need']) => ({ pane: 'p', space: 's', tab, label: 'l', need, secs: 0 })
  test('needing you beats working, and a tab with neither has no mark', () => {
    const rows = [row('b1', 'working'), row('b1', 'blocked'), row('b2', 'working'), row('b3', 'idle')]
    expect(tabNeed(rows, 'b1')).toBe('blocked')
    expect(tabNeed(rows, 'b2')).toBe('working')
    expect(tabNeed(rows, 'b3')).toBeUndefined()
    expect(tabNeed(rows, 'zz')).toBeUndefined()
  })
})

describe('a dropped path for the shell', () => {
  test('plain paths stay as they are, others are quoted safely', () => {
    expect(shellQuote('/Users/me/code/hq')).toBe('/Users/me/code/hq')
    expect(shellQuote('/Users/me/My Files/a b.txt')).toBe("'/Users/me/My Files/a b.txt'")
    expect(shellQuote("/tmp/it's")).toBe("'/tmp/it'\\''s'")
    expect(shellQuote('/tmp/$(rm -rf x)')).toBe("'/tmp/$(rm -rf x)'")
  })
})

describe('agent counts in words', () => {
  test('one agent, many agents', () => {
    expect(agentsText(1)).toBe('1 helper')
    expect(agentsText(3)).toBe('3 helpers')
  })
})

test('a floor keeps its branch line only when it has something to tell', () => {
  const git = (over: Partial<GitInfo>): GitInfo => ({ branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, gone: false, ...over })
  expect(showsBranch(undefined, false)).toBe(false)
  expect(showsBranch(git({}), false)).toBe(false)
  expect(showsBranch(git({ branch: 'master' }), false)).toBe(false)
  expect(showsBranch(git({ branch: 'fix/login' }), false)).toBe(true)
  expect(showsBranch(git({ behind: 3 }), false)).toBe(true)
  expect(showsBranch(git({ gone: true }), false)).toBe(true)
  expect(showsBranch(git({}), true)).toBe(true)
})
