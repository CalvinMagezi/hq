import { describe, expect, mock, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import type { NotificationItem } from '~/lib/notificationsApi'
import { t } from '~/strings'
import * as real from '~/context/WebSocketContext'

// A question's card can send its answer to the chat, so it asks for the socket.
mock.module('~/context/WebSocketContext', () => ({ ...real, useWS: () => ({ send: () => true, connected: true }) }))

const { NotificationCard } = await import('./NotificationCard')
const { NotificationDetail } = await import('./NotificationDetail')

// One item of each kind that waits for the owner, exactly as HQ sends it. HQ's own tests keep this file true
// (`crates/hq-web/src/waiting/tests.rs`), and the phone reads the same one.
const fixtures: Record<string, NotificationItem> = JSON.parse(
  readFileSync(join(import.meta.dir, '../../../../../crates/hq-web/tests/fixtures/waiting_items.json'), 'utf8'),
)

const card = (name: string) => draw(NotificationCard, fixtures[name])

async function draw(view: typeof NotificationCard | typeof NotificationDetail, item: NotificationItem): Promise<string> {
  // The fixtures carry one fixed time; a card that old would say it ran out.
  const notification = { ...item, created_at: new Date().toISOString() }
  const router = createRouter({
    routeTree: createRootRoute({
      component: () => createElement(view, { notification, onAction: async () => undefined, onAnswered: () => undefined, loadingAction: null }),
    }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(RouterProvider, { router })))
}

const escaped = (s: string) => renderToStaticMarkup(createElement('b', null, s)).slice(3, -4)

describe('what waits reads the way HQ says it', () => {
  // Every button HQ names is on the card, for the kinds the inbox card draws itself. A sandbox grant has
  // its own richer card and a handoff's or read-first request's Open is this card's own review control.
  for (const name of ['approval', 'approval_send', 'approval_loses', 'ask', 'helper_prompt', 'desk_cap', 'paused_helper', 'task_review', 'secret', 'sign_in']) {
    test(name, async () => {
      const html = await card(name)
      for (const b of fixtures[name].waiting!.buttons) expect(html).toContain(escaped(b.label))
    })
  }

  test('a request to be read first offers no Allow on the closed card', async () => {
    for (const name of ['approval_read_first', 'handoff']) {
      const html = await card(name)
      expect(html).toContain(t('notice_action_decline'))
      expect(html).toContain(t('approval_review_allow'))
      expect(html).not.toContain(t('notice_action_allow_once'))
    }
  })

  test('the chat stops and resumes a paused helper by name too', () => {
    const chat = readFileSync(join(import.meta.dir, '../chat/ChatApprovals.tsx'), 'utf8')
    expect(chat).toMatch(/kind === 'paused_helper'[\s\S]*?<WaitingButtons/)
  })

  test('a message to be sent is quoted with who it goes to', async () => {
    const quote = fixtures.approval_send.waiting!.quote!
    const html = await card('approval_send')
    expect(html).toContain(t('approval_quote_to', { to: quote.to! }))
    for (const line of quote.lines) expect(html).toContain(escaped(line))
    expect(html).toContain(t('approval_more'))
  })

  test('a paused helper is stopped or resumed by name, and a secret is never allowed from a card', async () => {
    for (const name of ['paused_helper', 'desk_cap', 'secret']) {
      expect(await card(name)).not.toContain(t('notice_action_allow_once'))
    }
  })
})

describe('the details page answers what waits the way its card does', () => {
  const stuck = {
    ...fixtures.helper_prompt,
    title: "Helper 'x' may be stuck",
    description: 'Session hs-7 on studio has shown the same screen for 12 minutes. Read it with `harness_session_logs`.',
    actions: ['approve', 'reject'],
    waiting: undefined,
    metadata: { score: 0, extra: { source_task: 'session-supervisor' } },
  } as unknown as NotificationItem

  for (const [name, item] of Object.entries({ ...fixtures, stuck })) {
    if (!['desk_cap', 'paused_helper', 'task_review', 'secret', 'stuck'].includes(name)) continue
    test(`${name} has its own buttons and no Allow`, async () => {
      const html = await draw(NotificationDetail, item)
      expect(html).not.toContain(t('notice_action_allow_once'))
      expect(html).not.toContain(`>${t('notice_action_decline')}<`)
      const words = name === 'stuck' ? [t('inbox_clear'), t('inbox_open_it_to_see')] : item.waiting!.buttons.map((b) => b.label)
      for (const w of words) expect(html.split(`>${escaped(w)}<`)).toHaveLength(2)
    })
  }

  test('a stuck helper is opened by its own id, with or without a link', async () => {
    for (const view of [NotificationCard, NotificationDetail]) expect(await draw(view, stuck)).toContain('href="/helpers/hs-7"')
  })

  test('an approval is still allowed or declined there', async () => {
    const html = await draw(NotificationDetail, fixtures.approval)
    expect(html).toContain(t('notice_action_decline'))
    expect(html).toContain(t('notice_action_allow_once'))
  })
})
