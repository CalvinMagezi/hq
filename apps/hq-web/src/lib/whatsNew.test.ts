import { describe, expect, test } from 'bun:test'
import { areaOrder, groupByArea, limitLines, parseWhatsNew, popupOnOpen, readSeen, unseenReleases, writeSeen, type WhatsNewDoc } from './whatsNew'

const doc: WhatsNewDoc = {
  build: 30,
  releases: [
    { build: 30, date: '2026-12-09', entries: [{ area: 'hq', text: 'Database fix' }, { area: 'phone', text: 'Search keeps its place' }] },
    { build: 25, date: '2026-12-08', entries: [] },
    { build: 20, date: '2026-12-08', entries: [{ area: 'desktop', text: 'Sidebar keeps its place' }, { area: 'phone', text: 'search keeps its place' }] },
    { build: 10, date: '2026-12-07', entries: [{ area: 'engine', text: 'Old' }] },
  ],
}

describe('parseWhatsNew', () => {
  test('keeps good lines and drops bad ones', () => {
    const parsed = parseWhatsNew({
      schema: 1,
      build: 5,
      releases: [{ build: 5, date: '2026-12-09', entries: [{ area: 'phone', text: '  Fast  ', pr: 3 }, { area: 'tv', text: 'x' }, { area: 'hq', text: '   ' }, 7] }, { build: 'x' }],
    })
    expect(parsed).toEqual({ build: 5, releases: [{ build: 5, date: '2026-12-09', entries: [{ area: 'phone', text: 'Fast', pr: 3 }] }] })
  })
  test('refuses anything that is not the file, such as the app answering with its own page', () => {
    expect(parseWhatsNew(null)).toBeNull()
    expect(parseWhatsNew('<!doctype html>')).toBeNull()
    expect(parseWhatsNew({ schema: 2, build: 1, releases: [] })).toBeNull()
    expect(parseWhatsNew({ schema: 1, build: 1.5, releases: [] })).toBeNull()
  })
  test('cuts a very long line', () => {
    const parsed = parseWhatsNew({ schema: 1, build: 1, releases: [{ build: 1, entries: [{ area: 'hq', text: 'a'.repeat(1000) }] }] })
    expect(parsed?.releases[0]?.entries[0]?.text.length).toBe(240)
  })
})

describe('what to show', () => {
  test('only releases newer than the last one seen, without empty ones', () => {
    expect(unseenReleases(doc, 10).map((r) => r.build)).toEqual([30, 20])
    expect(unseenReleases(doc, 30)).toEqual([])
    expect(unseenReleases(doc, null)).toEqual([])
  })
  test('the first run records the build and shows nothing', () => {
    expect(popupOnOpen(doc, null)).toEqual({ show: [], record: 30 })
  })
  test('a rolled back HQ records the older build, so the next update shows again', () => {
    expect(popupOnOpen(doc, 40)).toEqual({ show: [], record: 30 })
  })
  test('an update shows what is newer and records nothing until it is closed', () => {
    const { show, record } = popupOnOpen(doc, 10)
    expect(show.map((r) => r.build)).toEqual([30, 20])
    expect(record).toBeNull()
  })
  test('lines group by area in a fixed order and a repeated line is said once', () => {
    const g = groupByArea(unseenReleases(doc, 10))
    expect(g.map((x) => x.area)).toEqual(['phone', 'desktop', 'hq'])
    expect(g[0]?.lines.map((l) => l.text)).toEqual(['Search keeps its place'])
  })
  test('inside the desktop app its own lines come first', () => {
    const g = groupByArea(unseenReleases(doc, 10), areaOrder(true))
    expect(g.map((x) => x.area)).toEqual(['desktop', 'phone', 'hq'])
    expect(areaOrder(false)[0]).toBe('phone')
    // No page here, so no marker: the phone first.
    expect(areaOrder()[0]).toBe('phone')
  })
  test('the popup keeps a few lines and counts the rest', () => {
    const g = groupByArea([{ build: 1, date: '', entries: [1, 2, 3].map((n) => ({ area: 'phone' as const, text: `p${n}` })).concat([{ area: 'hq' as const, text: 'h1' }]) }])
    const { groups, left } = limitLines(g, 2)
    expect(groups.map((x) => x.lines.length)).toEqual([2])
    expect(left).toBe(2)
  })
})

describe('what was seen', () => {
  test('is a whole build number or nothing', () => {
    const store = new Map<string, string>()
    const s = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) }
    expect(readSeen(s)).toBeNull()
    writeSeen(1078, s)
    expect(readSeen(s)).toBe(1078)
    store.set('hq-whats-new-seen', 'abc')
    expect(readSeen(s)).toBeNull()
  })
})
