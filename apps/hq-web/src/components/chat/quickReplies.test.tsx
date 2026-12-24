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

  test('steps are ticked off one by one, whether the tap went at once or waited in line', () => {
    const c = card({ meta: { quick_replies: ['Get the preview', 'Send a helper'], quick_kind: 'steps' } })
    expect(quickState([c], c, now)).toEqual({ kind: 'open', options: ['Get the preview', 'Send a helper'], done: [] })
    const one = [c, user('u1', 'Get the preview', 'c1'), user('u2', 'something of my own')]
    expect(quickState(one, c, now)).toEqual({ kind: 'open', options: ['Send a helper'], done: ['Get the preview'] })
    expect(quickState([...one, user('u3', 'Send a helper')], c, now)).toEqual({ kind: 'open', options: [], done: ['Get the preview', 'Send a helper'] })
    // The same words sent before the card, or as the answer to another one, tick nothing.
    expect(quickState([user('u0', 'Send a helper'), c, user('u1', 'Send a helper', 'other')], c, now)).toMatchObject({ done: [] })
    // A day later what was not tapped is no longer offered.
    expect(quickState([c], c, now + QUICK_REPLY_MAX_AGE_MS)).toBeNull()
    expect(quickState(one, c, now + QUICK_REPLY_MAX_AGE_MS)).toMatchObject({ options: [], done: ['Get the preview'] })
  })

  test('what to say next is offered only until the owner says something', () => {
    const c = card({ meta: { quick_replies: ['Show me the numbers'], quick_kind: 'next' } })
    expect(quickState([user('u0', 'hi'), c], c, now)).toEqual({ kind: 'open', options: ['Show me the numbers'], next: true })
    expect(quickState([c, user('u1', 'thanks')], c, now)).toBeNull()
  })

  test('ticked steps are not buttons, and a guess at what comes next has no Something else', () => {
    const draw = (state: NonNullable<ReturnType<typeof quickState>>) =>
      renderToStaticMarkup(createElement(QuickReplies, { state, onPick: () => {}, onOther: () => {} }))
    const steps = draw({ kind: 'open', options: ['Send a helper'], done: ['Get the preview'] })
    expect(steps.match(/<button/g)?.length).toBe(2)
    expect(steps).toContain(t('chat_quick_sent', { text: 'Get the preview' }))
    expect(draw({ kind: 'open', options: ['Show me'], next: true })).not.toContain(t('chat_quick_other'))
    expect(draw({ kind: 'open', options: [], done: ['A'] })).not.toContain('<button')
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
