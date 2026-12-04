import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { parseView } from '~/lib/topicsApi'
import { awayView, markerItem, scaleView, settledView } from '~/lib/topicsFixtures'
import { parseItem } from '~/lib/topicsApi'
import { DayLabel, TagHeader, TopicCard, TopicGroupRow, TopicMarker } from './TopicRows'

const items = (raw: unknown) => parseView(raw)?.items ?? []
const render = (el: Parameters<typeof renderToStaticMarkup>[0]) => renderToStaticMarkup(el)
const noop = () => undefined

describe('a topic card', () => {
  const [factories, website] = items(awayView())
  test('is one button holding the name, where it stands and when', () => {
    if (factories.kind !== 'card') throw new Error('fixture')
    const out = render(createElement(TopicCard, { item: factories, onOpen: noop }))
    expect(out.match(/<button/g)).toHaveLength(1)
    expect(out).toContain('Software factories')
    expect(out).toContain('Three critiques saved. Next: shrink dry run 1.')
    expect(out).toContain('38 messages')
    expect(out).toContain('to 12:40')
  })
  test('one that needs the owner says so in words as well as colour, and in its label', () => {
    if (website.kind !== 'card') throw new Error('fixture')
    const out = render(createElement(TopicCard, { item: website, onOpen: noop }))
    expect(out).toContain('is-warn')
    expect(out).toContain('Needs you')
    expect(out).toMatch(/aria-label="Personal website, topic\. Needs you\./)
  })
  test('a running one shows a spinner and the word', () => {
    if (website.kind !== 'card') throw new Error('fixture')
    const out = render(createElement(TopicCard, { item: { ...website, needsOwner: false, running: true }, onOpen: noop }))
    expect(out).toContain('a-spin')
    expect(out).toContain('Running')
    expect(out).toContain('Helper running.')
  })
  test('with no line yet (before R4) it shows no empty line', () => {
    if (factories.kind !== 'card') throw new Error('fixture')
    const out = render(createElement(TopicCard, { item: { ...factories, line: undefined }, onOpen: noop }))
    expect(out).not.toContain('hq-tcard-line')
  })
  test('without a start time it says when it ended, not a made-up range', () => {
    if (factories.kind !== 'card') throw new Error('fixture')
    const out = render(createElement(TopicCard, { item: { ...factories, firstAt: undefined }, onOpen: noop }))
    expect(out).toMatch(/Until 12:40[^·]*· 38 messages/)
  })
  test('a tap opens that topic', () => {
    if (factories.kind !== 'card') throw new Error('fixture')
    // The click wiring is the button's onClick; the handler gets the topic and the first hidden message.
    const el = TopicCard({ item: factories, onOpen: (t, o) => seen.push([t.tag, o?.messageId]) })
    const seen: [string, string | undefined][] = []
    ;(el.props as { onClick: () => void }).onClick()
    expect(seen).toEqual([['software-factories', 't-fact-first']])
  })
})

describe('markers, groups and headers', () => {
  test('a marker is one small button naming the topic and its size', () => {
    const m = parseItem(markerItem())
    if (m?.kind !== 'marker') throw new Error('fixture')
    const out = render(createElement(TopicMarker, { item: m, onOpen: noop }))
    expect(out).toContain('Personal website · 12 messages')
    expect(out).toContain('hq-tmark')
  })
  test('a group says how many topics and names the newest three and the rest', () => {
    const g = items(scaleView())[0]
    if (g.kind !== 'group') throw new Error('fixture')
    const out = render(createElement(TopicGroupRow, { item: g, onOpen: noop }))
    expect(out).toContain('5 topics')
    expect(out).toContain('Taxes, Supplier quote, Reminders and 2 more')
    expect(out).toContain('aria-label="5 topics: Taxes, Supplier quote, Reminders and 2 more.')
  })
  test('a tag header is the #tag as a button above a stretch of a settled topic', () => {
    const h = items(settledView())[0]
    if (h.kind !== 'tag_header') throw new Error('fixture')
    const out = render(createElement(TagHeader, { item: h, onOpen: noop }))
    expect(out).toContain('#portfolio-launch')
    expect(out).toMatch(/aria-label="Topic portfolio-launch, /)
  })
  test('a day label reads Today for today', () => {
    expect(render(createElement(DayLabel, { at: new Date().toISOString() }))).toContain('Today')
  })
})
