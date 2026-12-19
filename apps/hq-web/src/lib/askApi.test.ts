import { describe, expect, test } from 'bun:test'
import {
  answerWords,
  askOf,
  buildAnswers,
  initialDraft,
  openAsk,
  pickOption,
  pickOther,
  readyToSend,
  typeOther,
  type AskMeta,
} from './askApi'
import { cardKind } from './inboxCard'
import type { NotificationItem } from './notificationsApi'

const ask: AskMeta = {
  ask_id: 'ask-1',
  title: 'Next for the launcher',
  status: 'pending',
  questions: [
    {
      id: 'next',
      header: 'Next step',
      question: 'What next?',
      options: [
        { id: 'a', label: 'Start 023', recommended: true, consequence: 'Starts 2 helpers' },
        { id: 'b', label: 'Review 019 first' },
        { id: 'c', label: 'Stop here' },
      ],
    },
    {
      id: 'where',
      header: 'Where',
      question: 'Which repos?',
      multi: true,
      options: [
        { id: 'hq', label: 'hq', recommended: true },
        { id: 'ek', label: 'ekyuma', recommended: true },
        { id: 'x', label: 'other repo' },
      ],
    },
  ],
}

function item(over: Partial<NotificationItem> & { ask?: AskMeta | null }): NotificationItem {
  const { ask: a, ...rest } = over
  return {
    id: 'n1',
    kind: 'action_needed',
    category: 'ask',
    title: 'Next',
    description: '',
    state: 'pending',
    created_at: '2026-12-19T10:00:00Z',
    metadata: a === null ? {} : { ask: a ?? ask },
    actions: ['ask_answer', 'snooze', 'dismiss'],
    ...rest,
  }
}

describe('ask draft', () => {
  test('HQ recommended option is preselected, every recommended one on a multi question', () => {
    const d = initialDraft(ask)
    expect(d.next.picked).toEqual(['a'])
    expect(d.where.picked).toEqual(['hq', 'ek'])
  })

  test('a single question swaps its pick and Other drops it; a multi question toggles', () => {
    let d = initialDraft(ask)
    d = pickOption(d, ask.questions[0], 'b')
    expect(d.next.picked).toEqual(['b'])
    d = pickOther(d, ask.questions[0])
    expect(d.next).toMatchObject({ picked: [], other: true })
    d = pickOption(d, ask.questions[0], 'c')
    expect(d.next).toMatchObject({ picked: ['c'], other: false })
    d = pickOption(d, ask.questions[1], 'hq')
    expect(d.where.picked).toEqual(['ek'])
    d = pickOther(d, ask.questions[1])
    expect(d.where).toMatchObject({ picked: ['ek'], other: true })
  })

  test('Send waits for a pick, or for Other with words in it', () => {
    let d = initialDraft(ask)
    expect(readyToSend(ask, d)).toBe(true)
    d = pickOther(d, ask.questions[0])
    expect(readyToSend(ask, d)).toBe(false)
    d = typeOther(d, 'next', '   ')
    expect(readyToSend(ask, d)).toBe(false)
    d = typeOther(d, 'next', 'Wait until Monday')
    expect(readyToSend(ask, d)).toBe(true)
  })

  test('the answer carries option ids and the owner words untouched but for the edges', () => {
    let d = initialDraft(ask)
    d = pickOther(d, ask.questions[0])
    d = typeOther(d, 'next', '  Do 023 only, skip 024  ')
    const out = buildAnswers(ask, d)
    expect(out.next).toEqual({ options: [], other: 'Do 023 only, skip 024' })
    expect(out.where).toEqual({ options: ['hq', 'ek'], other: null })
  })

  test('typed words are dropped when Other is no longer chosen', () => {
    let d = pickOther(initialDraft(ask), ask.questions[0])
    d = typeOther(d, 'next', 'stale words')
    d = pickOption(d, ask.questions[0], 'a')
    expect(buildAnswers(ask, d).next).toEqual({ options: ['a'], other: null })
  })

  test('the receipt names what was chosen', () => {
    const words = answerWords(ask, { next: { options: ['a'], other: null }, where: { options: ['hq'], other: 'and docs' } })
    expect(words).toBe('Start 023, hq, and docs')
  })
})

describe('ask item', () => {
  test('an item with metadata.ask is an ask card, never an approval', () => {
    expect(cardKind(item({}))).toBe('ask')
    expect(cardKind(item({ ask: null }))).toBe('update')
  })

  test('only an unanswered ask on a pending item is open', () => {
    expect(openAsk(item({}))?.ask_id).toBe('ask-1')
    expect(openAsk(item({ state: 'approved' }))).toBeNull()
    expect(openAsk(item({ ask: { ...ask, status: 'answered' } }))).toBeNull()
    expect(openAsk(item({ ask: { ...ask, status: 'declined' } }))).toBeNull()
    expect(openAsk(item({ ask: { ...ask, status: 'expired' } }))).toBeNull()
    expect(openAsk(item({ ask: { ...ask, status: 'snoozed' } }))?.ask_id).toBe('ask-1')
    expect(openAsk(item({ ask: { ...ask, status: 'parked' } }))?.ask_id).toBe('ask-1')
  })

  test('a malformed ask is ignored', () => {
    expect(askOf({ metadata: { ask: { ask_id: 5, questions: [] } as never } })).toBeNull()
    expect(askOf({ metadata: { ask: { ask_id: 'x' } as never } })).toBeNull()
  })
})
