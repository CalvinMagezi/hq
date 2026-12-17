import { expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { toThreadMessage, type ApiMessage } from '~/lib/threadApi'
import { AdvisorPanel, Chip } from './AdvisorPanel'

const advice = {
  callId: 'c1',
  advisor: 'gpt-6.1-terra',
  family: 'openai',
  lens: 'risk',
  verdict: 'concerns',
  headline: 'The retry loop can double-charge',
  points: ['No idempotency key', 'Timeout shorter than the call'],
  blindSpots: ['Refund path untested'],
  durationMs: 4200,
}

const html = (node: ReturnType<typeof createElement>) => renderToStaticMarkup(node)

test('a pending call shows the pulsing pill, and nothing when idle', () => {
  const pill = html(createElement(AdvisorPanel, { pending: [{ callId: 'c1', advisor: 'gpt-6.1-terra', lens: 'risk' }] }))
  expect(pill).toContain('Consulting gpt-6.1-terra (risk)...')
  expect(pill).toContain('animate-pulse')
  expect(html(createElement(AdvisorPanel, {}))).toBe('')
})

test('a finished call is a collapsed chip: dot, title, headline, no details', () => {
  const out = html(createElement(AdvisorPanel, { advice: [advice] }))
  expect(out).toContain('Second opinion · gpt-6.1-terra · risk')
  expect(out).toContain('The retry loop can double-charge')
  expect(out).toContain('aria-expanded="false"')
  expect(out).toContain('bg-amber-400')
  expect(out).not.toContain('No idempotency key')
})

test('the expanded chip lists points, blind spots and the footer', () => {
  const out = html(createElement(Chip, { advice, defaultOpen: true }))
  expect(out).toContain('aria-expanded="true"')
  expect(out).toContain('No idempotency key')
  expect(out).toContain('Blind spots')
  expect(out).toContain('Refund path untested')
  expect(out).toContain('openai · 4s')
})

test('each verdict has its own dot', () => {
  const dot = (verdict: string) => html(createElement(Chip, { advice: { ...advice, verdict } }))
  expect(dot('looks_solid')).toContain('bg-emerald-500/60')
  expect(dot('rethink')).toContain('bg-red-400')
})

test('a reloaded thread hydrates the same collapsed chip from meta.advice', () => {
  const saved: ApiMessage = {
    message_id: 'm1',
    thread_id: 't',
    role: 'assistant',
    content: 'done',
    created_at: '2026-12-17T10:00:00Z',
    meta: {
      advice: [
        { call_id: 'c1', advisor: 'gpt-6.1-terra', family: 'openai', lens: 'risk', verdict: 'concerns', headline: 'The retry loop can double-charge', points: ['No idempotency key', 'Timeout shorter than the call'], blind_spots: ['Refund path untested'], duration_ms: 4200 },
        { nonsense: true },
      ],
    },
  } as ApiMessage
  const m = toThreadMessage(saved)
  expect(m.advice).toEqual([advice])
  expect(html(createElement(AdvisorPanel, { advice: m.advice }))).toBe(html(createElement(AdvisorPanel, { advice: [advice] })))
})
