import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { toThreadMessage, toQuickReplies } from '~/lib/threadApi'
import { QUICK_REPLY_MAX_AGE_MS, quickState } from '~/lib/quickReplies'
import { QuickReplies } from './QuickReplies'
import { t } from '~/strings'

const at = '2026-12-04T10:00:00Z'
const now = Date.parse(at) + 60_000
const card = (extra = {}) =>
  toThreadMessage({ message_id: 'c1', thread_id: 't', role: 'assistant', content: 'Needs you: restart it?', created_at: at, meta: { quick_replies: ['Yes, restart it', 'No, leave it'] }, ...extra })
const user = (id: string, content: string, replyTo?: string) =>
  toThreadMessage({ message_id: id, thread_id: 't', role: 'user', content, created_at: at, reply_to: replyTo })

describe('quick replies', () => {
  test('only short, non-empty strings come through, at most three', () => {
    expect(toQuickReplies(['A', ' ', 7, 'B', 'C', 'D'])).toEqual(['A', 'B', 'C'])
    expect(toQuickReplies('Yes')).toBeUndefined()
    expect(toQuickReplies([])).toBeUndefined()
    expect(card().quickReplies).toEqual(['Yes, restart it', 'No, leave it'])
  })

  test('an unanswered recent card offers its buttons', () => {
    expect(quickState([card()], card(), now)).toEqual({ kind: 'open', options: ['Yes, restart it', 'No, leave it'] })
  })

  test('a later message that replies to the card, tapped or typed, answers it', () => {
    const c = card()
    expect(quickState([c, user('u1', 'No, leave it', 'c1')], c, now)).toEqual({ kind: 'answered', text: 'No, leave it' })
    // A message that answers some other card leaves this one open.
    expect(quickState([c, user('u1', 'Yes', 'other')], c, now)?.kind).toBe('open')
  })

  test('a stale card, or a message without options, shows nothing', () => {
    const c = card()
    expect(quickState([c], c, now + QUICK_REPLY_MAX_AGE_MS)).toBeNull()
    const plain = card({ meta: null })
    expect(quickState([plain], plain, now)).toBeNull()
  })

  test('the card draws its options, then Something else, and after an answer only what was said', () => {
    const open = renderToStaticMarkup(createElement(QuickReplies, { state: { kind: 'open', options: ['Yes, restart it', 'No, leave it'] }, onPick: () => {}, onOther: () => {} }))
    expect(open).toContain('Yes, restart it')
    expect(open).toContain('No, leave it')
    expect(open).toContain(t('chat_quick_other'))
    const done = renderToStaticMarkup(createElement(QuickReplies, { state: { kind: 'answered', text: 'No, leave it' }, onPick: () => {}, onOther: () => {} }))
    expect(done).toContain('No, leave it')
    expect(done).not.toContain('<button')
  })
})
