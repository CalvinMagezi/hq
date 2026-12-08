import { describe, expect, test } from 'bun:test'
import { load, offer, remember, save } from './recent'

describe('recent folders', () => {
  test('the newest is first, a repeat moves up, and the list is short', () => {
    let l: string[] = []
    for (const f of ['/a', '/b', '/c', '/a']) l = remember(l, f)
    expect(l).toEqual(['/a', '/c', '/b'])
    for (let i = 0; i < 20; i++) l = remember(l, `/x${i}`)
    expect(l.length).toBe(8)
    expect(l[0]).toBe('/x19')
  })

  test('folders open in a space are not offered again', () => {
    expect(offer(['/a', '/b', '/c'], ['/b'])).toEqual(['/a', '/c'])
  })

  test('what was saved comes back, and junk does not', () => {
    const mem = new Map<string, string>()
    const store = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) }
    expect(load(store)).toEqual([])
    save(store, ['/a', '/b'])
    expect(load(store)).toEqual(['/a', '/b'])
    mem.set('hq.recent', '[1,"rel","/ok"]')
    expect(load(store)).toEqual(['/ok'])
    mem.set('hq.recent', '{bad')
    expect(load(store)).toEqual([])
  })
})
