import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { AskCard } from './AskCard'
import { initialDraft, pickOther, typeOther, type AskMeta } from '~/lib/askApi'
import { snoozedLine } from '~/components/notifications/AskAnswer'

const noop = () => {}
const ask: AskMeta = {
  ask_id: 'ask-1',
  title: 'Next for the launcher',
  context: 'Helpers finished 019 and 022.',
  risk: 'R0',
  confidence: 0.8,
  questions: [
    {
      id: 'next',
      header: 'Next step',
      question: 'What should HQ do next?',
      options: [
        { id: 'a', label: 'Start 023 and 024', recommended: true, consequence: 'Starts 2 helpers now' },
        { id: 'b', label: 'Review 019 first', consequence: 'HQ waits' },
      ],
    },
  ],
}

describe('ask card', () => {
  test('shows the context, risk, a starred recommended option with its consequence, and Other', () => {
    const html = renderToStaticMarkup(createElement(AskCard, { ask, onSend: noop, onNotNow: noop }))
    expect(html).toContain('Helpers finished 019 and 022.')
    expect(html).toContain('Low risk')
    expect(html).toContain('data-testid="ask-recommended"')
    expect(html).toContain('Starts 2 helpers now')
    expect(html).toContain('HQ waits')
    expect(html).toContain('data-testid="ask-other-next"')
    expect(html).toContain('HQ is 80 per cent sure of its pick')
    expect(html).toContain('Not now')
    // The recommended option starts picked, so Send is on.
    expect(html).toMatch(/<input type="radio"[^>]*checked/)
    expect(html).not.toMatch(/data-testid="ask-send"[^>]*disabled/)
    expect(html).not.toMatch(/<button[^>]*disabled=""[^>]*data-testid="ask-send"/)
  })

  test('a sign-in that waits for the phone shows its number large, and no number when there is none', () => {
    const waiting: AskMeta = { ...ask, sign_in: { site: 'Microsoft', number: '42' } }
    const html = renderToStaticMarkup(createElement(AskCard, { ask: waiting, onSend: noop }))
    expect(html).toContain('<p class="a-display" data-testid="ask-sign-in-number">42</p>')
    const over: AskMeta = { ...ask, sign_in: { site: 'Microsoft' } }
    expect(renderToStaticMarkup(createElement(AskCard, { ask: over, onSend: noop }))).not.toContain('ask-sign-in-number')
  })

  test('a sign-in card is its instruction, the number and one tap for each thing HQ can do', () => {
    const waiting: AskMeta = { ...ask, sign_in: { site: 'Microsoft', number: '42' } }
    const html = renderToStaticMarkup(createElement(AskCard, { ask: waiting, onSend: noop, onNotNow: noop, onDismiss: noop }))
    expect(html).toContain('What should HQ do next?')
    expect(html).toContain('data-testid="ask-tap-a"')
    expect(html).toContain('data-testid="ask-tap-b"')
    for (const gone of ['type="radio"', 'ask-send', 'ask-not-now', 'ask-dismiss', 'ask-other-next', 'ask-risk']) expect(html).not.toContain(gone)
  })

  test('Send is off until Other has words, and the field is open only when Other is chosen', () => {
    let d = pickOther(initialDraft(ask), ask.questions[0])
    let html = renderToStaticMarkup(createElement(AskCard, { ask, defaultDraft: d, onSend: noop }))
    expect(html).toContain('data-testid="ask-other-text-next"')
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-testid="ask-send"/)
    d = typeOther(d, 'next', 'Wait for Monday')
    html = renderToStaticMarkup(createElement(AskCard, { ask, defaultDraft: d, onSend: noop }))
    expect(html).toContain('Wait for Monday')
    expect(html).not.toMatch(/<button[^>]*disabled=""[^>]*data-testid="ask-send"/)
  })

  test('a multi question renders checkboxes and the card holds at most four questions', () => {
    const many: AskMeta = {
      ...ask,
      questions: Array.from({ length: 6 }, (_, i) => ({
        id: `q${i}`,
        header: 'H',
        question: `Question ${i}`,
        multi: true,
        options: [
          { id: 'a', label: 'A' },
          { id: 'b', label: 'B' },
        ],
      })),
    }
    const html = renderToStaticMarkup(createElement(AskCard, { ask: many, onSend: noop }))
    expect(html).toContain('type="checkbox"')
    expect(html).toContain('Question 3')
    expect(html).not.toContain('Question 4')
  })

  test('Skip this question shows only when the card can be dismissed', () => {
    expect(renderToStaticMarkup(createElement(AskCard, { ask, onSend: noop }))).not.toContain('Skip this question')
    expect(renderToStaticMarkup(createElement(AskCard, { ask, onSend: noop, onDismiss: noop }))).toContain('Skip this question')
  })

  test('a put-off ask says when it returns, and a passed time says nothing', () => {
    const later = Math.floor(Date.now() / 1000) + 3600
    expect(snoozedLine({ status: 'snoozed', snoozed_until: later })).toContain('Put off until')
    expect(snoozedLine({ status: 'snoozed', snoozed_until: 1 })).toBeNull()
    expect(snoozedLine({ status: 'pending', snoozed_until: later })).toBeNull()
  })
})
