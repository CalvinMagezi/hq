import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { runsSomething } from '~/lib/chatApprovals'
import type { NotificationItem } from '~/lib/notificationsApi'
import { t } from '~/strings'
import { ApprovalCard, type ApprovalCardProps } from './ApprovalCard'

const card = (props: Partial<ApprovalCardProps>) =>
  renderToStaticMarkup(createElement(ApprovalCard, { quoteTitle: 'What it will run', inWords: 'Three coding programs are not set up.', onDecline: () => {}, onAllow: () => {}, ...props }))

const item = (over: Partial<NotificationItem>) => ({ category: 'helper-setup', metadata: {}, ...over }) as NotificationItem

describe('an ask that runs no tool', () => {
  test('shows its words once and never says HQ could not read it', () => {
    const html = card({ runs: false })
    expect(html).not.toContain(t('approval_not_read'))
    expect(html).not.toContain('What it will run')
    expect(html.split('Three coding programs').length).toBe(2)
  })

  test('still has to be reviewed first when HQ says so', () => {
    const html = card({ runs: false, requireDetailsFirst: true })
    expect(html).toContain(t('approval_review_allow'))
    expect(html).not.toContain(t('notice_action_allow_once'))
  })

  test('a tool request HQ cannot read keeps the warning', () => {
    expect(card({ runs: true })).toContain(t('approval_not_read'))
    expect(card({})).toContain(t('approval_not_read'))
    expect(card({ runs: false, tool: 'host_run' })).toContain('host_run')
  })

  test('only an item with no tool behind it counts as words', () => {
    expect(runsSomething(item({}))).toBe(false)
    expect(runsSomething(item({ category: 'owner-approval' }))).toBe(true)
    expect(runsSomething(item({ metadata: { approval: { tool: 'x' } } as unknown as NotificationItem['metadata'] }))).toBe(true)
  })
})

test('two cards on a page have two names', () => {
  expect(card({ title: 'HQ asks to host run' })).toContain('aria-label="HQ needs your OK: HQ asks to host run"')
})

test("HQ's words are left out when they only say the command again", () => {
  const words = 'words</p>'
  expect(card({ command: 'cargo test  --workspace', inWords: 'cargo test --workspace' })).not.toContain(words)
  expect(card({ command: 'cargo test', inWords: 'Runs the tests before the pull request.' })).toContain(words)
})
