import { describe, expect, test } from 'bun:test'
import { FIRST, OFFICES, PLACES, backBadge, rowBadge, landing, load, officeOf, other, parse, placeOf, placesFor, remember, save, whereIs } from './office'

describe('the places of each office', () => {
  test('every place is in exactly one office, and each office has some', () => {
    expect(new Set(PLACES.map((p) => p.view)).size).toBe(PLACES.length)
    expect(placesFor('front').map((p) => p.label)).toEqual(['Chat', 'Needs you', 'Notes and topics'])
    expect(placesFor('back').map((p) => p.label)).toEqual(['Overview', 'Terminals', 'Tasks', 'Browser tests', 'This computer'])
    expect(placesFor('front').length + placesFor('back').length).toBe(PLACES.length)
    expect(OFFICES.map((o) => o.office)).toEqual(['front', 'back'])
  })

  test('the office is worked out from the place on show', () => {
    for (const p of PLACES) expect(officeOf(p.view), p.view).toBe(p.office)
    expect(officeOf('web:/inbox/abc-1')).toBe('front')
    expect(officeOf('web:/settings/devices')).toBe('front')
    expect(officeOf('web:/')).toBe('front')
    expect(officeOf('web:/helpers')).toBe('back')
    expect(officeOf('web:/helpers/h-1')).toBe('back')
    expect(officeOf('web:/something-new')).toBe('front')
    expect(officeOf('terminals')).toBe('back')
  })

  test('a deep page is still its place', () => {
    expect(placeOf('web:/inbox/abc-1')?.view).toBe('web:/inbox')
    expect(placeOf('web:/helpers/h-1')?.view).toBe('terminals')
    expect(placeOf('web:/nowhere')).toBeUndefined()
    expect(placeOf('web:/')?.view).toBe('web:/chat')
  })

  test('Settings is in the front office but lights no row, and is not where the office returns to', () => {
    expect(placeOf('web:/settings')).toBeUndefined()
    expect(placeOf('web:/settings/devices')).toBeUndefined()
    expect(officeOf('web:/settings')).toBe('front')
    const mem = { front: 'web:/notes', back: 'terminals' }
    expect(remember(mem, 'web:/settings')).toBe(mem)
    expect(landing(remember(mem, 'web:/settings'), 'front')).toBe('web:/notes')
    expect(placeOf('hub')?.label).toBe('This computer')
  })

  test('a panel counts as on show only while it covers the terminals', () => {
    expect(whereIs('terminals', 'tests')).toBe('tests')
    expect(whereIs('terminals', 'fleet')).toBe('fleet')
    expect(whereIs('terminals', null)).toBe('terminals')
    expect(whereIs('web:/chat', 'tests')).toBe('web:/chat')
    expect(officeOf(whereIs('terminals', 'fleet'))).toBe('back')
  })
})

describe('switching office', () => {
  test('each office keeps where the person was, and switching lands there', () => {
    let mem = { ...FIRST }
    mem = remember(mem, 'web:/notes')
    mem = remember(mem, 'tests')
    expect(landing(mem, 'front')).toBe('web:/notes')
    expect(landing(mem, 'back')).toBe('tests')
    expect(other(mem, 'web:/notes')).toBe('tests')
    expect(other(mem, 'tests')).toBe('web:/notes')
    // Back in the front office at an inbox item, then away and back: the inbox, not the item.
    mem = remember(mem, 'web:/inbox/abc-1')
    expect(landing(mem, 'front')).toBe('web:/inbox')
  })

  test('a place that is not one of the list changes nothing', () => {
    const mem = { ...FIRST }
    expect(remember(mem, 'web:/nowhere')).toBe(mem)
    expect(remember(mem, 'web:/chat')).toBe(mem)
  })

  test('first time round: Chat in front, the Overview behind', () => {
    expect(FIRST).toEqual({ front: 'web:/chat', back: 'fleet' })
    expect(other(FIRST, 'fleet')).toBe('web:/chat')
    expect(other(FIRST, 'terminals')).toBe('web:/chat')
  })
})

describe('what is kept', () => {
  test('a kept place comes back, in its own office only', () => {
    const store = new Map<string, string>()
    const fake = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) }
    save(fake, { front: 'web:/notes', back: 'web:/tasks' })
    expect(load(fake)).toEqual({ front: 'web:/notes', back: 'web:/tasks' })
  })

  test('junk, a missing value and a place in the wrong office fall back to the first places', () => {
    expect(parse(null)).toEqual(FIRST)
    expect(parse('not json')).toEqual(FIRST)
    expect(parse(JSON.stringify({ front: 'web:/admin', back: 'web:/chat' }))).toEqual(FIRST)
    expect(parse(JSON.stringify({ front: 'terminals', back: 7 }))).toEqual(FIRST)
  })

  test('a store that throws does not break the window', () => {
    const broken = {
      getItem: () => {
        throw new Error('off')
      },
      setItem: () => {
        throw new Error('full')
      },
    }
    expect(load(broken)).toEqual(FIRST)
    expect(() => save(broken, FIRST)).not.toThrow()
  })
})

describe('the count on the Back office switch', () => {
  test('nothing for none, the number, and 9+ past nine', () => {
    expect(backBadge(0)).toBe('')
    expect(backBadge(3)).toBe('3')
    expect(backBadge(12)).toBe('9+')
  })
})

describe('the number on a row', () => {
  const inbox = PLACES.find((p) => p.view === 'web:/inbox')!
  test('only Needs you carries what waits in HQ, and nothing shows when nothing waits', () => {
    expect(rowBadge(inbox, 3)).toBe('3')
    expect(rowBadge(inbox, 12)).toBe('9+')
    expect(rowBadge(inbox, 0)).toBe('')
    for (const p of PLACES.filter((x) => x !== inbox)) expect(rowBadge(p, 5), p.view).toBe('')
  })
})
