// A dev-only entry: the Terminals page against fixed sample data, so it can be opened and screenshotted
// in an ordinary browser with no Rust side running. Never bundled into the app. Build and serve with
// `bun run dev:mock` from apps/desktop, then open http://localhost:5180/terminals-mock.html.
// Query param `?state=split | find | end` or `?enddesk` opens those views for visual inspection.
import type { Backend, HubRead } from '../src/terminals/api'
import { startPage } from '../src/terminals/page'
import type { DeskChanges, PaneEvent, PaneInfo, View } from '../src/terminals/types'

const HOME = '/Users/you'
const PARAMS = new URLSearchParams(window.location.search)
const STATE = PARAMS.get('state') ?? ''
const SPLIT_MODE = STATE === 'split' || STATE === 'find'

const SAMPLE_CHANGES: DeskChanges = {
  files: [
    { path: 'src/auth.rs', added: 18, removed: 4, untracked: false },
    { path: 'tests/login.rs', added: 31, removed: 0, untracked: true },
    { path: 'Cargo.lock', added: 2, removed: 2, untracked: false },
  ],
  truncated: false,
  total: 3,
}

function pane(name: string, agent: string | null, need: PaneInfo['need'], title: string, cwd: string, ageSecs: number, asks?: string): PaneInfo {
  return { name, agent, need, title, cwd, quiet_secs: need === 'idle' ? 480 : 3, age_secs: ageSecs, pid: 4100, since_secs: ageSecs, asks: asks ?? null }
}

const P1_ROOT = { kind: 'pane' as const, id: 'p1', folder: `${HOME}/code/project-one` }
const P2_ROOT = { kind: 'pane' as const, id: 'p2', folder: `${HOME}/code/project-one` }

const VIEW: View = {
  home: HOME,
  reachable: true,
  layout: {
    version: 1,
    active: 's1',
    spaces: [
      {
        id: 's1',
        folder: `${HOME}/code/project-one`,
        active_tab: 't1',
        tabs: SPLIT_MODE
          ? [{ id: 't1', name: 'Fix login', focus: 'p2', root: { kind: 'split', id: 'sp1', dir: 'right', ratio: 0.5, a: P1_ROOT, b: P2_ROOT } }]
          : [
              { id: 't1', name: 'Fix login', focus: 'p1', root: P1_ROOT },
              { id: 't2', name: 'Tests', focus: 'p2', root: P2_ROOT },
            ],
      },
      { id: 's2', folder: `${HOME}/code/project-two`, active_tab: 't3', tabs: [{ id: 't3', name: 'Package release', focus: 'p3', root: { kind: 'pane', id: 'p3', folder: `${HOME}/code/project-two` } }] },
      { id: 's3', folder: `${HOME}/code/project-three`, active_tab: 't4', tabs: [{ id: 't4', name: 'Port the inbox', focus: 'p4', root: { kind: 'pane', id: 'p4', folder: `${HOME}/code/project-three` } }] },
    ],
  },
  git: {
    s1: { branch: 'main', ahead: 0, behind: 3, upstream: 'origin/main' },
    s2: { branch: 'release/1.4', ahead: 1, behind: 0 },
    s3: { branch: 'develop', ahead: 0, behind: 0 },
  },
  panes: {
    p1: pane('Fix login', 'claude', 'working', 'Fix login', `${HOME}/code/project-one`, 720),
    p2: pane('Tests', 'codex', 'working', 'Tests', `${HOME}/code/project-one`, 180),
    p3: pane('Package release', 'claude', 'blocked', 'Wants to run npm publish', `${HOME}/code/project-two`, 240, 'Run npm publish?'),
    p4: pane('Port the inbox', 'gemini', 'idle', 'Waiting on the build', `${HOME}/code/project-three`, 480),
  },
  helpers: [pane('Review PR 212', 'claude', 'working', 'Two findings so far', `${HOME}/code/project-one`, 2460)],
  lanes: [],
  agents: [
    { id: 'claude-code', name: 'Claude Code' },
    { id: 'codex', name: 'Codex' },
    { id: 'antigravity', name: 'Antigravity' },
  ],
}

const SAMPLE_OUTPUT: Record<string, string> = {
  p1: [
    '~/code/project-one  main',
    '',
    '* Fix the login redirect after sign-in',
    '  Read src/auth.rs (212 lines)',
    '  Edit src/auth.rs',
    '  + let next = safe_next(&query.next);',
    '  - let next = query.next.clone();',
    '  Summary 412 tests run: 412 passed',
    '',
  ].join('\r\n'),
  p2: [
    '~/code/project-one  tests',
    '',
    'codex running the workspace test suite',
    '',
    'PASS auth::login::redirect_keeps_next',
    'PASS auth::login::refuses_offsite_next',
    'PASS auth::login::empty_next_goes_home',
    'PASS session::expires_after_idle',
    '1,204 of 2,926',
    '',
  ].join('\r\n'),
}

const paneHandlers = new Set<(e: PaneEvent) => void>()
const commandHandlers = new Set<(c: string) => void>()
const views = new Set<(v: string) => void>()
let current = 'terminals'
const HUB_SAMPLES: Record<HubRead['kind'], unknown> = {
  inbox: [],
  desks: [],
  desk_spend: {
    sessions: [
      { session_id: 'p1', spent_usd: 1.15, cap_usd: 5.0, paused: false },
      { session_id: 'p3', spent_usd: 0.55, cap_usd: 5.0, paused: false },
    ],
  },
  shift: {
    desks: {
      finished: [
        { session_id: 'p1', label: 'Docs sweep', harness: 'claude', task_display_id: 'T-42', status: 'done', ended_at: '2026-12-10T05:12:00Z' },
        { session_id: 's-remote-1', label: 'Fix login tests', harness: 'codex', task_display_id: 'T-38', status: 'done', ended_at: '2026-12-10T06:05:00Z' },
      ],
      finished_total: 2,
      failed: [{ session_id: 's-remote-2', label: 'Nightly build', harness: 'codex', task_display_id: 'T-51', status: 'failed', ended_at: '2026-12-10T06:30:00Z' }],
      failed_total: 1,
      waiting: [{ session_id: 'p3', label: 'Package release', harness: 'claude', task_display_id: 'T-54', status: 'waiting', waiting_since: '2026-12-10T04:46:00Z' }],
      waiting_total: 1,
    },
  },
  hosts: [],
}

// `?state=empty` is a first run with no folder open; `?state=down` is a terminal host that does not answer.
if (STATE === 'empty' || STATE === 'down') {
  VIEW.layout = { version: 1, active: null, spaces: [] } as unknown as View['layout']
  VIEW.helpers = []
  VIEW.panes = {}
  VIEW.reachable = STATE !== 'down'
}

const backend: Backend = {
  start: async () => undefined,
  view: async () => VIEW,
  act: async (action) => {
    ;((window as unknown as { __acts?: unknown[] }).__acts ??= []).push(action)
    if (action.type === 'new_desk') {
      const space = VIEW.layout.spaces.find((s) => s.id === action.space)
      if (space) {
        const id = `t${space.tabs.length + 10}`
        const paneId = `p${space.tabs.length + 10}`
        space.tabs.push({ id, name: action.job.slice(0, 40), focus: paneId, root: { kind: 'pane', id: paneId, folder: `${space.folder}/.hq-desks/${action.branch}` } })
        space.active_tab = id
        VIEW.layout.active = space.id
      }
    }
    return VIEW
  },
  open: async (id) => {
    const sample = SAMPLE_OUTPUT[id]
    if (!sample) return
    const data = btoa(sample)
    setTimeout(() => paneHandlers.forEach((h) => h({ pane: id, kind: 'screen', data })), 30)
  },
  input: async () => undefined,
  resize: async () => undefined,
  detach: async () => undefined,
  complete: async () => [],
  chooseFolder: async () => null,
  reveal: async () => undefined,
  openUrl: async () => undefined,
  changes: async () => SAMPLE_CHANGES,
  onDrop: async () => () => undefined,
  setSidebar: async (width) => width,
  show: async (view) => {
    current = view
    views.forEach((h) => h(view))
  },
  current: async () => current,
  mods: async () => ({ rows: [], theme: null, actions: [], too_many: false }),
  setMod: async () => ({ rows: [], theme: null, actions: [], too_many: false }),
  onPane: async (handler) => {
    paneHandlers.add(handler)
    return () => paneHandlers.delete(handler)
  },
  onCommand: async (handler) => {
    commandHandlers.add(handler)
    return () => commandHandlers.delete(handler)
  },
  onView: async (handler) => {
    views.add(handler)
    return () => views.delete(handler)
  },
  // Sample answers for hub_read; each feature that reads HQ adds its own shape here.
  hubRead: async (what) => HUB_SAMPLES[what.kind],
  agentUsage: async (agent) => {
    const now = Date.now()
    const at = (mins: number) => new Date(now + mins * 60_000).toISOString()
    if (agent.startsWith('codex')) return { confidence: 'live', account: null, windows: [{ label: '5 hours', kind: 'five_hour', used_percent: 91, resets_at: at(40) }, { label: '7 days', kind: 'weekly', used_percent: 30, resets_at: at(60 * 50) }] }
    return { confidence: 'live', account: 'max', windows: [{ label: '5 hours', kind: 'five_hour', used_percent: 42, resets_at: at(130) }, { label: '7 days', kind: 'weekly', used_percent: 83, resets_at: at(60 * 70) }] }
  },
  hubAsk: async () => new Promise((resolve) => setTimeout(() => resolve('This is a sample answer from the dev mock.'), 600)),
  onFront: async (handler) => {
    const on = () => handler(true)
    const off = () => handler(false)
    window.addEventListener('focus', on)
    window.addEventListener('blur', off)
    return () => {
      window.removeEventListener('focus', on)
      window.removeEventListener('blur', off)
    }
  },
  onWaiting: async (handler) => {
    handler(3)
    return () => undefined
  },
}

startPage(backend)
if (new URLSearchParams(location.search).has('shift')) {
  document.getElementById('clock')?.click()
}

if (STATE === 'find') {
  setTimeout(() => {
    const rightPane = document.querySelector<HTMLElement>('.pane[data-pane="p2"]')
    const textarea = rightPane?.querySelector<HTMLElement>('.xterm-helper-textarea')
    textarea?.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', metaKey: true, bubbles: true, cancelable: true }))
    const input = rightPane?.querySelector<HTMLInputElement>('.find input')
    if (input) {
      input.value = 'login'
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }
  }, 400)
}

if (STATE === 'end' || PARAMS.has('enddesk')) {
  setTimeout(() => commandHandlers.forEach((h) => h('close_pane')), 300)
}

// `?newdesk` opens the New desk modal on load so it can be inspected or screenshotted directly.
const params = new URLSearchParams(window.location.search)
if (params.has('newdesk')) {
  setTimeout(() => {
    document.querySelector<HTMLButtonElement>('.row .add-desk')?.click()
    if (params.get('newdesk') === 'filled') {
      const area = document.querySelector<HTMLTextAreaElement>('.nd-textarea')
      if (area) {
        area.value = 'Make the login page keep the next value when it is empty'
        area.dispatchEvent(new Event('input', { bubbles: true }))
      }
    }
  }, 150)
}
