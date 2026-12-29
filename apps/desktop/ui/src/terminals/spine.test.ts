import { describe, expect, test } from 'bun:test'
import { HQ, PLACES, ROOMS, badge, hqToggle, placeOf, rowBadge, whereIs } from './spine'

describe('the spine', () => {
  test('HQ first, the floors, then the rooms with Inbox first and Building last', () => {
    expect(new Set(PLACES.map((p) => p.view)).size).toBe(PLACES.length)
    expect(HQ.view).toBe('web:/chat')
    expect(ROOMS.map((p) => p.label)).toEqual(['Inbox', 'Map', 'Screens', 'Tasks', 'Vault', 'Test lab', 'Building'])
  })

  test('a deep page is still its place', () => {
    expect(placeOf('web:/inbox/abc-1')?.label).toBe('Inbox')
    expect(placeOf('web:/helpers/h-1')?.view).toBe('terminals')
    expect(placeOf('web:/screen')?.label).toBe('Screens')
    expect(placeOf('web:/nowhere')).toBeUndefined()
    expect(placeOf('web:/')).toBe(HQ)
    expect(placeOf('hub')?.label).toBe('Building')
  })

  test('the web app settings page lights no row', () => {
    expect(placeOf('web:/settings')).toBeUndefined()
    expect(placeOf('web:/settings/devices')).toBeUndefined()
  })

  test('a panel counts as on show only while it covers the terminals', () => {
    expect(whereIs('terminals', 'tests')).toBe('tests')
    expect(whereIs('terminals', 'fleet')).toBe('fleet')
    expect(whereIs('terminals', 'shift')).toBe('shift')
    expect(whereIs('terminals', null)).toBe('terminals')
    expect(whereIs('web:/chat', 'tests')).toBe('web:/chat')
  })
})

describe('going to HQ', () => {
  test('goes to HQ from anywhere, and back to where the person was from HQ', () => {
    expect(hqToggle('terminals', 'terminals')).toBe('web:/chat')
    expect(hqToggle('web:/notes', 'terminals')).toBe('web:/chat')
    expect(hqToggle('web:/chat', 'fleet')).toBe('fleet')
    expect(hqToggle('web:/', 'web:/tasks')).toBe('web:/tasks')
  })
})

describe('the number on a row', () => {
  const signoff = PLACES.find((p) => p.view === 'web:/inbox')!
  test('only Inbox carries what waits, nothing shows when nothing waits, 9+ past nine', () => {
    expect(rowBadge(signoff, 3)).toBe('3')
    expect(rowBadge(signoff, 12)).toBe('9+')
    expect(rowBadge(signoff, 0)).toBe('')
    for (const p of PLACES.filter((x) => x !== signoff)) expect(rowBadge(p, 5), p.view).toBe('')
    expect(badge(0)).toBe('')
  })
})
