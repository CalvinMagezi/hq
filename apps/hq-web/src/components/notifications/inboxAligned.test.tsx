import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import type { NotificationItem } from '~/lib/notificationsApi'
import { t } from '~/strings'
import { InboxView, type InboxViewProps } from './InboxView'
import { NotificationCard } from './NotificationCard'
import { NotificationDetail } from './NotificationDetail'
import { countByKind, updateKind } from './updateKind'

const root = join(import.meta.dir, '..', '..', '..')

const item = (over: Partial<NotificationItem> & { id: string }): NotificationItem => ({
  kind: 'action_needed',
  category: 'system',
  title: 'HQ needs your OK',
  description: 'Delete 3 old backups.',
  state: 'pending',
  created_at: new Date().toISOString(),
  metadata: {},
  actions: ['approve', 'reject'],
  ...over,
})

const approval = item({
  id: 'a1',
  metadata: { approval: { tool: 'bash', args: { command: 'rm old.tar' }, loses: true, verb: 'delete', tainted: false } },
})
const spawnArgs = { harness: 'claude-total', host: 'laptop', goal: 'Fix the login test' }
const spawn = item({
  id: 's1',
  title: 'HQ wants to start claude-total on laptop',
  description: 'If approved, it starts a claude-total helper on laptop, inside its normal sandbox.',
  metadata: {
    approval: {
      tool: 'harness_session_spawn',
      args: spawnArgs,
      loses: false,
      verb: null,
      tainted: false,
      summary: [
        { label: 'Helper', value: 'claude-total' },
        { label: 'Computer', value: 'laptop' },
        { label: 'Goal', value: 'Fix the login test' },
      ],
    },
  },
})
const taskUpdate = item({ id: 'u1', kind: 'value_item', title: 'A task is ready to check', actions: ['dismiss'], metadata: { extra: { source_task: 'task_ready_for_review' } } })
const taskCheck = item({ id: 't1', title: 'GARDEN-004: Write the README', description: 'A long task description.', metadata: { extra: { source_task: 'task_ready_for_review' }, link: '/tasks?task=abc123' } })
const hqUpdate = item({ id: 'u2', kind: 'value_item', title: 'Backup finished', actions: ['dismiss'] })

const base: InboxViewProps = {
  tab: 'pending',
  onTab: () => undefined,
  items: [],
  updatesCount: 0,
  query: '',
  onQuery: () => undefined,
  filter: 'all',
  onFilter: () => undefined,
  selected: null,
  checkedAt: null,
  refreshing: false,
  onRefresh: () => undefined,
  onAction: async () => undefined,
  onClear: () => undefined,
  onAnswered: () => undefined,
  loadingAction: null,
  onOpenLink: () => undefined,
}

async function inRouter(node: () => ReturnType<typeof createElement>): Promise<string> {
  const router = createRouter({
    routeTree: createRootRoute({ component: node }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(RouterProvider, { router })))
}

const view = (over: Partial<InboxViewProps>) => inRouter(() => createElement(InboxView, { ...base, ...over }))

// web-matches-phone B5: the Inbox on the design's panes, cards and rows (AlignedInbox, AlignedInbox2).
describe('the Inbox panes', () => {
  test('the first screen is one column with no tabs, search or counts, and the history behind it', async () => {
    const html = await view({ items: [approval], updatesCount: 4, checkedAt: new Date() })
    expect(html).toContain('a-panes hq-panes no-list')
    expect(html).not.toContain('class="a-tabs"')
    expect(html).not.toContain('class="a-search"')
    expect(html).not.toContain('<em')
    expect(html).toContain(t('inbox_history_link'))
  })

  test('Updates and Done are a list and a detail pane, with a quiet dot on Updates and a way back', async () => {
    const html = await view({ tab: 'all', items: [hqUpdate], updatesCount: 4 })
    expect(html).toContain('class="a-panes hq-panes"')
    expect(html).toContain('a-pane a-pane-list')
    expect(html).toContain('a-pane a-pane-detail')
    expect(html).toContain('class="a-tabs"')
    expect(html).not.toContain('<em class="need">')
    expect(html).toContain('aria-label="Unread updates"')
    expect(html).toContain(`aria-label="${t('inbox_back')}"`)
    expect(html).toContain('class="a-search"')
  })

  test('the open item takes the whole width below 1024 and carries Back', async () => {
    const html = await view({ items: [approval], selected: approval })
    expect(html).toContain('a-panes hq-panes is-detail')
    expect(html).toContain('a-ib a-back')
  })

  test('an approval with a summary opens on its facts and tucks the raw call under Show the exact request', async () => {
    // The list pane beside it has its own card; this is the details pane only.
    const whole = await view({ items: [spawn], selected: spawn })
    const html = whole.slice(whole.indexOf('aria-label="Details"'))
    const details = html.indexOf('<details')
    expect(html).toContain('data-testid="approval-summary"')
    expect(html.indexOf('data-testid="approval-summary"')).toBeLessThan(details)
    for (const part of ['Helper', 'claude-total', 'Computer', 'laptop', 'Goal', 'Fix the login test']) expect(html).toContain(part)
    expect(html).toContain(`<summary>${t('approval_show_call')}</summary>`)
    expect(html).not.toContain(t('approval_quote_inbox'))
    // The tool name and its JSON live only inside the collapsed block, which has no `open` attribute.
    expect(html).not.toMatch(/<details[^>]* open/)
    const raw = html.slice(details)
    expect(raw).toContain('harness_session_spawn')
    expect(raw).toContain('&quot;harness&quot;')
    expect(html.slice(0, details)).not.toContain('harness_session_spawn')
  })

  test('an approval with no summary keeps its raw call in view on the details page', async () => {
    const whole = await view({ items: [approval], selected: approval })
    const html = whole.slice(whole.indexOf('aria-label="Details"'))
    expect(html).toContain(t('approval_quote_inbox'))
    expect(html).not.toContain('data-testid="approval-summary"')
    expect(html).not.toContain(t('approval_show_call'))
  })
})

describe('Needs you cards', () => {
  test('an approval is an .a-card.needs with the quote, then Decline before the answer', async () => {
    const html = await view({ items: [approval] })
    expect(html).toContain('class="a-card needs"')
    expect(html).toContain('class="a-av a-warn-t"')
    expect(html).toContain('class="a-quote"')
    expect(html.indexOf(t('notice_action_decline'))).toBeGreaterThan(-1)
    expect(html.indexOf(t('notice_action_decline'))).toBeLessThan(html.indexOf('a-btn danger'))
    expect(html).toContain(t('approval_allow_verb', { verb: 'delete' }))
  })

  test('a plain notice follows the same card, with Clear as its one answer', async () => {
    const html = await inRouter(() =>
      createElement(NotificationCard, { notification: item({ id: 'n1', actions: ['dismiss'], description: 'Look it over.' }), onAction: async () => undefined, onAnswered: () => undefined, loadingAction: null }),
    )
    expect(html).toContain('a-card needs')
    expect(html).toContain('a-card-head')
    expect(html).toContain('Look it over.')
    expect(html).toContain(`>${t('inbox_clear')}<`)
  })

  test('a task to check offers Check it, which opens the task, and never Allow or Decline (Inbox board)', async () => {
    const html = await inRouter(() =>
      createElement(NotificationCard, { notification: taskCheck, onAction: async () => undefined, onAnswered: () => undefined, loadingAction: null }),
    )
    expect(html).toContain(`>${t('tasks_check_it')}<`)
    expect(html).toContain('href="/tasks?task=abc123"')
    expect(html).toContain(t('tasks_finished_plain'))
    expect(html).not.toContain(t('approval_quote_inbox'))
    expect(html).not.toContain('Allow once')
    expect(html).not.toContain('A long task description.')
  })

  test('a new sign-in offers It was me and a red Sign it out', async () => {
    const html = await inRouter(() =>
      createElement(NotificationCard, {
        notification: item({ id: 's1', metadata: { sign_in: { device_id: 'd1' } } }),
        onAction: async () => undefined,
        onAnswered: () => undefined,
        loadingAction: null,
      }),
    )
    expect(html).toContain(`<button type="button" class="a-btn secondary">${t('it_was_me')}`)
    expect(html).toContain(`<button type="button" class="a-btn danger">${t('sign_it_out')}`)
    expect(html).not.toContain('--ink')
  })
})

describe('Updates and Done', () => {
  test('an update is an .a-msg under a day .a-grp, with the four chips', async () => {
    const html = await view({ tab: 'all', items: [taskUpdate, hqUpdate], updatesCount: 2, onClearAll: () => undefined })
    expect(html.indexOf('class="a-grp"')).toBeGreaterThan(-1)
    expect(html.indexOf('class="a-grp"')).toBeLessThan(html.indexOf('class="a-msg"'))
    expect(html).toContain('a-msg-main')
    expect(html).toContain('a-msg-time')
    for (const chip of ['search_chip_all', 'search_chip_tasks', 'search_chip_helpers', 'inbox_chip_hq'] as const) expect(html).toContain(t(chip))
    expect(html).toContain(t('inbox_clear_all_updates'))
    expect(html).not.toContain('a-card')
  })

  test('the chip counts follow what the item already carries, and unclear items count under HQ', () => {
    const helper = item({ id: 'h', kind: 'value_item', metadata: { extra: { source_task: 'session-supervisor' } } })
    const linked = item({ id: 'l', kind: 'value_item', metadata: { link: '/tasks/t1' } })
    expect([taskUpdate, helper, linked, hqUpdate].map(updateKind)).toEqual(['tasks', 'helpers', 'tasks', 'hq'])
    expect(countByKind([taskUpdate, helper, linked, hqUpdate])).toEqual({ all: 4, tasks: 2, helpers: 1, hq: 1 })
  })

  test('a chip narrows the rows', async () => {
    const html = await view({ tab: 'all', items: [taskUpdate, hqUpdate], filter: 'tasks' })
    expect(html).toContain('A task is ready to check')
    expect(html).not.toContain('Backup finished')
  })
})

describe('nothing needs you', () => {
  test('is a calm screen with the catalogue words once HQ has answered', async () => {
    const html = await view({ checkedAt: new Date(2026, 10, 5, 14, 32) })
    expect(html).toContain('data-testid="inbox-quiet"')
    expect(html).toContain(t('inbox_nothing_needs_title'))
    // Only a browser that rings promises to ring, and that is not known until it has been asked.
    expect(html).not.toContain(t('inbox_nothing_needs_body'))
  })

  test('says nothing before HQ has answered once', async () => {
    expect(await view({ checkedAt: null })).not.toContain('a-empty')
  })

  test('is not claimed when the last look at HQ failed', async () => {
    expect(await view({ checkedAt: new Date(), loadFailed: true })).not.toContain('inbox-quiet')
  })
})

describe('while you were away', () => {
  const news = (i: number) => item({ id: `w${i}`, kind: 'value_item', title: `Result ${i}`, description: `Line ${i}`, actions: ['dismiss'], section: 'away' })

  test('shows five lines at most, with no count and nothing to clear', async () => {
    const html = await view({ checkedAt: new Date(), away: [1, 2, 3, 4, 5, 6, 7].map(news) })
    expect(html.match(/data-testid="away-line"/g)).toHaveLength(5)
    expect(html).toContain(t('away_card_title'))
    expect(html).toContain('Result 5')
    expect(html).not.toContain('Result 6')
    expect(html).not.toContain(t('inbox_clear'))
  })

  test('a file or a page gets an Open, a plain result none', async () => {
    const file = item({ id: 'f', kind: 'value_item', title: 'Sheet ready', metadata: { artifact_path: 'Exports/week.xlsx' } })
    expect(await view({ away: [file] })).toContain(`>${t('inbox_open_line')}<`)
    expect(await view({ away: [news(1)] })).not.toContain(`>${t('inbox_open_line')}<`)
  })

  test('is left out when there is nothing to say', async () => {
    expect(await view({ items: [approval] })).not.toContain(t('away_card_title'))
  })
})

describe('the open item', () => {
  const wait = (n: NotificationItem) => inRouter(() => createElement(NotificationDetail, { notification: n, onAction: async () => undefined, onAnswered: () => undefined, loadingAction: null }))

  test('details are .a-drow rows and the answers sit in a footer after the text', async () => {
    const html = await wait(approval)
    for (const key of ['inbox_d_asked_by', 'inbox_d_when', 'inbox_d_waits_until'] as const) expect(html).toContain(`<span>${t(key)}</span>`)
    expect(html.match(/class="a-drow"/g)?.length).toBe(3)
    expect(html.indexOf('class="a-quote"')).toBeLessThan(html.indexOf('hq-inbox-foot'))
    expect(html.indexOf(t('notice_action_decline'))).toBeLessThan(html.indexOf('a-btn danger'))
  })
})

describe('an item that hands over a file', () => {
  const wait = (n: NotificationItem) => inRouter(() => createElement(NotificationDetail, { notification: n, onAction: async () => undefined, onAnswered: () => undefined, loadingAction: null }))
  const withFile = item({
    id: 'f1',
    kind: 'value_item',
    title: 'Weekly sheet is ready',
    actions: ['dismiss'],
    metadata: { artifact_path: 'Exports/2026-12/week.xlsx' },
  })

  test('the open item offers the file by name, and an item without one does not', async () => {
    const html = await wait(withFile)
    expect(html).toContain('data-testid="inbox-file"')
    expect(html).toContain('week.xlsx')
    expect(html).not.toContain('/api/vault-asset')
    expect(await wait(hqUpdate)).not.toContain('data-testid="inbox-file"')
  })
})

describe('the files this item owns', () => {
  const dir = join(root, 'src', 'components', 'notifications')
  const files = [...readdirSync(dir).filter((f) => !f.includes('.test.')).map((f) => join(dir, f)), join(root, 'src', 'routes', 'inbox.tsx')]
  test('no Tailwind colours, old card classes or fixed overlays are left', () => {
    for (const file of files) {
      const text = readFileSync(file, 'utf8')
      for (const gone of ['emerald', 'purple', 'cyan', 'rose', 'amber-', 'neutral-', 'hq-card', 'rounded-2xl', 'fixed inset-0', 'glass']) {
        expect(text.includes(gone), `${file} has ${gone}`).toBe(false)
      }
    }
  })
})

describe('keeping the inbox: read, Done, silence', () => {
  const fresh = item({ id: 'n1', kind: 'value_item', title: 'Disk is filling up', actions: ['dismiss'], read: false, topic: 'upkeep' })
  const seen = item({ id: 'n2', kind: 'value_item', title: 'Backup finished', actions: ['dismiss'], read: true, topic: 'upkeep', silenced: true })

  test('an unread update is marked, a read one is not, and an older HQ marks nothing', async () => {
    const html = await view({ tab: 'all', items: [fresh, seen, hqUpdate], updatesCount: 3, onReadAll: () => undefined, onClearAll: () => undefined })
    expect(html.match(/data-unread/g)?.length).toBe(1)
    expect(html).toContain(t('inbox_read_all'))
    expect(html).toContain(t('inbox_clear_all_updates'))
    expect(html).toContain(`aria-label="${t('inbox_silenced')}"`)
  })

  test('Mark all as read shows only while something is unread, and Done can be cleared', async () => {
    const updates = await view({ tab: 'all', items: [seen], updatesCount: 1, onClearAll: () => undefined })
    expect(updates).not.toContain(t('inbox_read_all'))
    const done = await view({ tab: 'resolved', items: [item({ id: 'd1', state: 'approved', actions: [] })], onClearDone: () => undefined })
    expect(done).toContain(t('inbox_clear_done'))
    expect(await view({ tab: 'resolved', items: [] })).not.toContain(t('inbox_clear_done'))
  })

  test('only a topic can be silenced: what HQ asks itself never offers it', async () => {
    const helper = item({ id: 'h1', topic: 'helpers', title: "Helper 'x' is waiting for you", actions: ['dismiss'] })
    const offered = await view({ tab: 'pending', items: [helper], selected: helper, onSilence: () => undefined })
    expect(offered).toContain(t('silence_this_helpers'))
    const own = { ...approval, topic: 'hq' }
    const html = await view({ tab: 'pending', items: [own], selected: own, onSilence: () => undefined })
    for (const key of ['silence_this_helpers', 'silence_this_tasks', 'silence_this_tips', 'silence_this_upkeep', 'silence_this_email'] as const) expect(html).not.toContain(t(key))
  })
})

describe('what folds away', () => {
  const dialog = { session_id: 's', seq: 1, kind: 'q', question: null, command: null, options: [], approve: null, answered: false }
  const helperAsk = item({ id: 'h1', owner_only: false, source_group: 'helpers', metadata: { dialog } })
  test('two cards show whole and the rest fold into one line', async () => {
    const more = ['b', 'c', 'd'].map((id) => ({ ...approval, id, title: `Ask ${id}` }))
    const html = await view({ items: [approval, ...more] })
    expect(html.match(/class="a-card needs"/g)).toHaveLength(2)
    expect(html).toContain('2 more waiting for you')
  })
  test('requests that never ask for attention are one closed row under Updates', async () => {
    const html = await view({ tab: 'all', alsoWaiting: [helperAsk] })
    expect(html).toContain(t('inbox_also_waiting'))
    expect(html).toContain('aria-expanded="false"')
    expect(html).not.toContain('class="a-card needs"')
    expect(await view({ items: [approval], alsoWaiting: [helperAsk] })).not.toContain(t('inbox_also_waiting'))
  })
  test('three helper updates in a day are one digest row', async () => {
    const helperUpdate = (id: string) => item({ id, kind: 'value_item', actions: ['dismiss'], title: `Helper ${id}`, metadata: { extra: { source_task: 'session-supervisor' } } })
    const html = await view({ tab: 'all', items: [helperUpdate('a'), helperUpdate('b'), helperUpdate('c'), hqUpdate], updatesCount: 4 })
    expect(html).toContain('3 helper updates')
    expect(html).toContain('Backup finished')
  })
  test('what waits for later is one closed row with its count', async () => {
    const html = await view({ tab: 'all', items: [hqUpdate], later: [taskUpdate], updatesCount: 1 })
    expect(html).toContain('Waiting for later · 1')
  })
  test('the doors to Tasks and Helpers are in the history, not on the bar', async () => {
    const html = await view({ tab: 'all' })
    expect(html).toContain('href="/tasks"')
    expect(html).toContain('href="/helpers"')
  })
  test('Done lists the sites that were allowed for good, each with a visible Remove', async () => {
    const html = await view({ tab: 'resolved', sites: ['docs.example.com'] })
    expect(html).toContain('Read pages on docs.example.com')
    expect(html).toContain('Remove')
  })
})

describe('the catch-up card', () => {
  test('waits inside the closed Also waiting row, never on the first screen', async () => {
    const helperAsk = item({ id: 'h1', owner_only: false, source_group: 'helpers' })
    const html = await view({ tab: 'all', alsoWaiting: [helperAsk], pile: { waiting: 8, old: 5, rest: 3 }, onClearOld: () => undefined })
    expect(html).toContain(t('inbox_also_waiting'))
    expect(html).not.toContain('Clear old')
    expect(await view({ items: [approval], pile: { waiting: 8, old: 5, rest: 3 } })).not.toContain('Clear old')
  })
  test('Done lists what was cleared with Restore', async () => {
    const gone = item({ id: 'g', state: 'dismissed', metadata: { dialog: { session_id: 's', seq: 1, kind: 'q', question: null, command: null, options: [], approve: null, answered: false } } })
    const html = await view({ tab: 'resolved', cleared: [gone] })
    expect(html).toContain('No longer waiting · 1')
    expect(html).toContain('Cleared, not allowed. Kept 30 days.')
  })
})
