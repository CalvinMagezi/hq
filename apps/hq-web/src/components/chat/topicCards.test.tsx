import { describe, expect, test } from 'bun:test'
import { createElement, type ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { toReportsOn, toTopicCards, type TopicCard } from '~/lib/topicCards'
import { parseDetail, startersNow, type Topic } from '~/lib/topicsApi'
import { topicCardNow } from '~/lib/topicSections'
import { TopicCardView } from './TopicCards'
import { TopicStarters } from './TopicStarters'

const TOPIC = { id: 't1', tag: 'website', name: 'Website' }
const draw = (card: TopicCard, more: Partial<ComponentProps<typeof TopicCardView>> = {}) =>
  renderToStaticMarkup(createElement(TopicCardView, { card, now: null, busy: false, said: null, onOpen: () => undefined, onAnswer: () => undefined, ...more }))

describe('reading topic cards', () => {
  test('a card this page cannot read keeps its place, so an answer names the right one', () => {
    const cards = toTopicCards([{ kind: 'later' }, { kind: 'offer', name: 'Laptop', prompt: 'Compare three.' }, { kind: 'sent', name: 'Website', topic: TOPIC, prompt: 'Fix it.' }])
    expect(cards?.[0]).toBeNull()
    expect(cards?.[1]).toEqual({ offer: true, topic: undefined, name: 'Laptop', prompt: 'Compare three.', answer: undefined })
    expect(cards?.[2]?.topic).toEqual(TOPIC)
  })

  test('nothing readable is no cards', () => {
    expect(toTopicCards([{ kind: 'later' }])).toBeUndefined()
    expect(toTopicCards('x')).toBeUndefined()
  })

  test('a report names its topic', () => {
    expect(toReportsOn({ topic_id: 't1', tag: 'website', name: 'Website', thread_id: 'x' })).toEqual(TOPIC)
    expect(toReportsOn({ tag: 'website' })).toBeUndefined()
  })
})

describe('a topic card', () => {
  test('an offer shows the words a tap sends, with Send it there and Not now', () => {
    const out = draw({ offer: true, name: 'New laptop', prompt: 'Compare three laptops.' })
    expect(out).toContain('Start a topic: New laptop?')
    expect(out).toContain('Compare three laptops.')
    expect(out).toContain('>Send it there<')
    expect(out).toContain('>Not now<')
    expect(draw({ offer: true, name: 'Website', topic: TOPIC, prompt: 'x' })).toContain('Carry on in Website?')
  })

  test('work already passed on says what goes on there and leads there', () => {
    const out = draw({ offer: false, name: 'Website', topic: TOPIC, prompt: 'Fix it.' }, { now: 'working' })
    expect(out).toContain('Passed to Website')
    expect(out).toContain('HQ is working on it.')
    expect(out).toContain('>Open Website<')
    expect(out).not.toContain('Not now')
  })

  test('an offer taken reads as passed on, and one turned down is gone', () => {
    expect(draw({ offer: true, name: 'Website', topic: TOPIC, prompt: 'x', answer: 'taken' })).toContain('>Open Website<')
    expect(draw({ offer: true, name: 'Website', topic: TOPIC, prompt: 'x', answer: 'declined' })).toBe('')
  })

  test('what waits for the owner comes before what is running', () => {
    const topic = { ...TOPIC, needsOwner: false, running: true, chat: { threadId: 'c', running: true, needsOwner: true, unread: true } } as Topic
    expect(topicCardNow(topic)).toBe('needs')
    expect(topicCardNow({ ...topic, chat: undefined })).toBe('working')
    expect(topicCardNow(undefined)).toBeNull()
  })
})

describe('ready messages in a topic', () => {
  test('they stand only while nothing was said since', () => {
    const starters = { items: ['Compare the plans'], after: 'm9' }
    expect(startersNow(starters, 'm9')).toEqual(['Compare the plans'])
    expect(startersNow(starters, 'm10')).toEqual([])
    expect(startersNow({ items: ['Catch me up on this'] }, undefined)).toEqual(['Catch me up on this'])
    expect(startersNow({ items: ['Catch me up on this'] }, 'm1')).toEqual([])
    expect(startersNow(undefined, undefined)).toEqual([])
  })

  test('they are read from the topic page and drawn as buttons', () => {
    const raw = { topic: { ...TOPIC, state: 'open' }, starters: { items: ['Compare the plans', 3, ' '], after: 'm9' } }
    expect(parseDetail(raw)?.starters).toEqual({ items: ['Compare the plans'], after: 'm9' })
    expect(renderToStaticMarkup(createElement(TopicStarters, { items: ['Compare the plans'], onSay: () => undefined }))).toContain('>Compare the plans<')
    expect(renderToStaticMarkup(createElement(TopicStarters, { items: [], onSay: () => undefined }))).toBe('')
  })
})
