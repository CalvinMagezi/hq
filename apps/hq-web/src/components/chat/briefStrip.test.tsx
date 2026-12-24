import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { BriefCard, BriefReceipt, whyBriefFailed, type BriefCardProps } from './BriefStrip'
import { toBrief, offeredTasks, type Brief } from '~/lib/briefsApi'
import { HqHttpError } from '~/lib/hqAuth'
import { readBriefFolded, writeBriefFolded } from '~/lib/briefFold'
import { t, tn } from '~/strings'

const morning: Brief = {
  id: 'brf_1',
  slot: 'morning',
  headline: '2 need you, 1 due today',
  suggestions: 0,
  groups: [
    { section: 'needs_you', rows: [{ key: 'a', text: '2 requests wait, the oldest 3 days', open: 'inbox', start: null }], more: 0 },
    { section: 'due', rows: [{ key: 'b', text: 'Pay rent is due today', open: 'task:T-4', start: null }], more: 0 },
  ],
}

const evening: Brief = {
  ...morning,
  slot: 'evening',
  suggestions: 2,
  groups: [
    ...morning.groups,
    {
      section: 'tonight',
      rows: [
        { key: 'c', text: 'T-7 Tidy the notes', open: null, start: 'T-7' },
        { key: 'd', text: 'T-8 Rename the exports', open: null, start: 'T-8' },
      ],
      more: 0,
    },
  ],
}

const noop = () => {}
const draw = (brief: Brief, open = false, folded = false) => {
  const props: BriefCardProps = { brief, open, folded, busy: false, error: null, onToggle: noop, onFold: noop, onGotIt: noop, onSnooze: noop, onSkip: noop, onStart: noop, onChoose: noop, onRowAct: noop }
  return renderToStaticMarkup(createElement(BriefCard, props))
}

describe('BriefCard', () => {
  test('a closed morning card has the facts and one Got it button', () => {
    const out = draw(morning)
    expect(out).toContain('2 need you, 1 due today')
    expect(out).toContain(t('brief_got_it'))
    expect(out).not.toContain(t('brief_snooze'))
  })

  test('Skip today is on the closed card, next to Start and Details, so a brief can be dismissed without opening it', () => {
    for (const b of [morning, evening]) {
      const out = draw(b)
      expect(out).toContain(t('brief_skip'))
      expect(out).toContain(t('brief_details'))
      expect(out.split(t('brief_skip')).length - 1).toBe(1)
    }
  })

  test('an evening card with overnight suggestions leads with Start N', () => {
    const out = draw(evening)
    expect(out).toContain(tn('brief_start', 2))
    expect(out).not.toContain(t('brief_tomorrow'))
  })

  test('an open card shows every section, per-row choices, Snooze and Skip today', () => {
    const out = draw(evening, true)
    expect(out).toContain(t('brief_section_tonight'))
    expect(out).toContain(t('brief_start_row'))
    expect(out).toContain(t('brief_tomorrow'))
    expect(out).toContain(t('brief_snooze'))
    expect(out).toContain(t('brief_skip'))
    expect(out.split(t('brief_skip')).length - 1).toBe(1)
    expect(out).toContain(t('brief_got_it'))
  })
})

test('a refused tap says why, and only a fault says to try again', () => {
  expect(whyBriefFailed(new HqHttpError('This brief has ended.', 409))).toBe('This brief has ended.')
  expect(whyBriefFailed(new HqHttpError('database is locked', 500))).toBe(t('brief_failed'))
  expect(whyBriefFailed(new TypeError('Failed to fetch'))).toBe(t('brief_failed'))
})

describe('the folded card', () => {
  test('is its headline and one button that opens it again, whatever was open before', () => {
    for (const open of [false, true]) {
      const out = draw(evening, open, true)
      expect(out).toContain(evening.headline)
      expect(out).toContain('aria-expanded="false"')
      expect(out).toContain(t('brief_unfold'))
      expect(out.split('<button').length - 1).toBe(1)
      expect(out).not.toContain('T-7 Tidy the notes')
      expect(out).not.toContain('2 requests wait')
    }
  })

  test('the whole card has a way to fold it', () => {
    expect(draw(morning)).toContain(t('brief_fold'))
  })

  test('the choice is kept in the browser, and blocked storage reads as not folded', () => {
    const g = globalThis as { window?: unknown }
    const had = g.window
    const store = new Map<string, string>()
    try {
      g.window = { localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k) } }
      expect(readBriefFolded()).toBe(false)
      writeBriefFolded(true)
      expect(readBriefFolded()).toBe(true)
      writeBriefFolded(false)
      expect(readBriefFolded()).toBe(false)
      g.window = {}
      writeBriefFolded(true)
      expect(readBriefFolded()).toBe(false)
    } finally {
      g.window = had
    }
  })
})

const cleanup: Brief = {
  ...morning,
  groups: [
    ...morning.groups,
    {
      section: 'stuck',
      rows: [{ key: 'stale:9:11', text: '9 tasks sat in progress with nobody on them, the oldest 82 days', open: 'tasks', start: null, act: 'park_stale' }],
      more: 0,
    },
  ],
}

describe('the park all row', () => {
  test('an open card draws Park all beside the cleanup row and nowhere else', () => {
    const open = draw(cleanup, true)
    expect(open).toContain(t('brief_park_all'))
    expect(open.split(t('brief_park_all')).length - 1).toBe(1)
    expect(draw(morning, true)).not.toContain(t('brief_park_all'))
  })

  test('the closed card keeps its one button, so a tap on the facts never parks anything', () => {
    expect(draw(cleanup)).not.toContain(t('brief_park_all'))
  })

  test('the action name survives reading the server body', () => {
    const b = toBrief({ brief: { id: 'brf_2', slot: 'morning', brief: { headline: 'h', suggestions: 0, groups: cleanup.groups } } })
    expect(b?.groups[2]?.rows[0]?.act).toBe('park_stale')
  })
})

describe('BriefReceipt', () => {
  test('offers Undo only when the tap can be undone', () => {
    expect(renderToStaticMarkup(createElement(BriefReceipt, { receipt: 'acked', onUndo: noop }))).toContain(t('brief_undo'))
    const started = renderToStaticMarkup(createElement(BriefReceipt, { receipt: 'started', onUndo: null }))
    expect(started).not.toContain(t('brief_undo'))
    expect(started).toContain(t('brief_receipt_started'))
  })
})

describe('toBrief', () => {
  const body = (brief: unknown) => ({ brief: { id: 'brf_1', slot: 'morning', brief } })

  test('reads a stored brief and lists what it offers to start', () => {
    const b = toBrief(body({ headline: 'h', suggestions: 1, groups: evening.groups }))
    expect(b?.id).toBe('brf_1')
    expect(offeredTasks(b as Brief)).toEqual(['T-7', 'T-8'])
  })

  test('no brief, a bad body or an empty card draws nothing', () => {
    expect(toBrief({ brief: null })).toBeNull()
    expect(toBrief(null)).toBeNull()
    expect(toBrief(body({ headline: '', groups: [] }))).toBeNull()
    expect(toBrief(body({ headline: 'h', groups: [{ section: 'due', rows: [] }] }))).toBeNull()
    expect(toBrief({ brief: { id: 'x', slot: 'noon', brief: { headline: 'h', groups: [] } } })).toBeNull()
  })
})
