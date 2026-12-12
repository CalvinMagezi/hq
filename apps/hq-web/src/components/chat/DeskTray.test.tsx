import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import type { HarnessSession } from '~/lib/sessionsApi'
import { DeskTray, MAX_DESK_ROWS, deskState, selectDeskRows, shortAgentName } from './DeskTray'
import { SessionsPanel } from './SessionsPanel'

const NOW_MS = Date.UTC(2026, 11, 10, 12, 0, 0)

function sqliteAt(minutesAgo: number): string {
  return new Date(NOW_MS - minutesAgo * 60_000).toISOString().slice(0, 19).replace('T', ' ')
}

function makeSession(id: string, over: Partial<HarnessSession> = {}): HarnessSession {
  return {
    id,
    harness: 'claude-code',
    agent_name: 'claude-code',
    label: `Session ${id}`,
    host: 'native',
    cwd: `/work/${id}`,
    status: 'running',
    agent_status: 'working',
    last_seen_at: sqliteAt(2),
    drive: false,
    mode: 'observe',
    goal: null,
    done_criteria: null,
    drive_blocked_by: [],
    drive_off_reason: null,
    nudges_sent: 0,
    pending_wake: null,
    last_driven_at: null,
    created_at: sqliteAt(10),
    task: null,
    owner_thread: null,
    archived: false,
    ...over,
  }
}

async function renderTray(sessions: HarnessSession[]): Promise<string> {
  const view = createElement(DeskTray, { sessions, nowMs: NOW_MS })
  const router = createRouter({
    routeTree: createRootRoute({ component: () => view }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

describe('DeskTray', () => {
  test('is hidden when there are no running sessions', async () => {
    expect(await renderTray([])).toBe('')
    const inactive = [
      makeSession('done-exited', { status: 'exited', agent_status: 'done' }),
      makeSession('archived-run', { status: 'running', archived: true }),
    ]
    expect(await renderTray(inactive)).toBe('')
  })

  test('orders waiting first, then working, then done and quiet', () => {
    const quiet = makeSession('q', { agent_status: 'idle', last_seen_at: sqliteAt(1) })
    const done = makeSession('d', { agent_status: 'done', last_seen_at: sqliteAt(2) })
    const working = makeSession('w', { agent_status: 'working', last_seen_at: sqliteAt(3) })
    const waiting = makeSession('b', { agent_status: 'blocked', last_seen_at: sqliteAt(4) })

    const summary = selectDeskRows([quiet, done, working, waiting])
    expect(summary.rows.map((r) => r.session.id)).toEqual(['b', 'w', 'd', 'q'])
    expect(summary.rows.map((r) => r.state)).toEqual(['waiting', 'working', 'done', 'quiet'])
    expect(summary.overflowCount).toBe(0)
  })

  test('caps at 4 rows and shows an overflow count line', async () => {
    const sessions = [
      makeSession('w1', { agent_status: 'working', label: 'API fixes', last_seen_at: sqliteAt(1) }),
      makeSession('w2', { agent_status: 'working', label: 'Web deck', last_seen_at: sqliteAt(2) }),
      makeSession('w3', { agent_status: 'working', label: 'Docs pass', last_seen_at: sqliteAt(3) }),
      makeSession('w4', { agent_status: 'working', label: 'Bench run', last_seen_at: sqliteAt(4) }),
      makeSession('w5', { agent_status: 'working', label: 'Lint fix', last_seen_at: sqliteAt(5) }),
      makeSession('wait1', { agent_status: 'blocked', label: 'Deploy check', detail: 'Needs OK to push', last_seen_at: sqliteAt(6) }),
    ]

    const summary = selectDeskRows(sessions)
    expect(summary.rows).toHaveLength(MAX_DESK_ROWS)
    expect(summary.rows[0].session.id).toBe('wait1')
    expect(summary.overflowCount).toBe(2)
    expect(summary.overflowState).toBe('working')

    const html = await renderTray(sessions)
    expect(html).toContain('At their desks')
    expect(html).toContain('Deploy check')
    expect(html).toContain('2 more working')
    expect(html.match(/class="hq-desk-row"/g)).toHaveLength(MAX_DESK_ROWS)
    expect(html).toContain('href="/helpers/wait1"')
    expect(html).toContain('href="/helpers"')
  })

  test('renders state bars, short agent names, bold labels, status colours, and ages', async () => {
    const sessions = [
      makeSession('s-wait', { harness: 'claude-code', label: 'Auth', agent_status: 'blocked', detail: 'Waiting for confirm', last_seen_at: sqliteAt(3) }),
      makeSession('s-work', { harness: 'codex', label: 'Tests', agent_status: 'working', detail: 'Running suite', last_seen_at: sqliteAt(5) }),
      makeSession('s-done', { harness: 'github-copilot', label: 'Refactor', agent_status: 'done', last_seen_at: sqliteAt(12) }),
      makeSession('s-idle', { harness: 'cursor', label: 'Scratch', agent_status: 'idle', last_seen_at: sqliteAt(60) }),
    ]

    expect(shortAgentName('claude-code')).toBe('Claude')
    expect(shortAgentName('github-copilot')).toBe('Copilot')
    expect(shortAgentName('codex')).toBe('Codex')
    expect(deskState(sessions[0])).toBe('waiting')

    const html = await renderTray(sessions)
    expect(html).toContain('hq-desk-bar is-waiting')
    expect(html).toContain('hq-desk-bar is-working')
    expect(html).toContain('hq-desk-bar is-done')
    expect(html).toContain('hq-desk-bar is-quiet')
    expect(html).toContain('>Claude<')
    expect(html).toContain('>Codex<')
    expect(html).toContain('>Copilot<')
    expect(html).toContain('>Cursor<')
    expect(html).toContain('<b class="hq-desk-label a-body-sm-b">Auth</b>')
    expect(html).toContain('hq-desk-status a-cap a-warn-t">Waiting for confirm')
    expect(html).toContain('hq-desk-status a-cap a-muted">Running suite')
    expect(html).toContain('>3m<')
    expect(html).toContain('>1h<')
  })

  test('renders inside SessionsPanel under At their desks when desks are running, and hides when empty', async () => {
    const renderPanel = async (desks: HarnessSession[]) => {
      const view = createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(SessionsPanel, {
          sessions: [],
          desks,
          busy: new Set(),
          onDrive: () => {},
          onUnwatch: () => {},
        }),
      )
      const router = createRouter({
        routeTree: createRootRoute({ component: () => view }),
        history: createMemoryHistory({ initialEntries: ['/'] }),
      })
      await router.load()
      return renderToStaticMarkup(createElement(RouterProvider, { router }))
    }

    const emptyHtml = await renderPanel([])
    expect(emptyHtml).not.toContain('At their desks')
    expect(emptyHtml).not.toContain('data-testid="desk-tray"')

    const withDesksHtml = await renderPanel([makeSession('d1', { label: 'Build fix', agent_status: 'working' })])
    expect(withDesksHtml).toContain('At their desks')
    expect(withDesksHtml).toContain('Build fix')
    expect(withDesksHtml).toContain('data-testid="desk-tray"')
  })
})
