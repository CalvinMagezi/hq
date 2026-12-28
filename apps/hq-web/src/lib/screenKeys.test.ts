import { describe, expect, test } from 'bun:test'
import { typedOne, withHeld } from './screenKeys'

describe('held modifiers', () => {
  test('go with a click and with a key', () => {
    expect(withHeld([{ type: 'click', x: 0.1, y: 0.2 }], ['cmd'])).toEqual({ used: true, actions: [{ type: 'click', x: 0.1, y: 0.2, mods: ['cmd'] }] })
    expect(withHeld([{ type: 'key', key: 'tab' }], ['cmd', 'shift']).actions).toEqual([{ type: 'key', key: 'tab', mods: ['cmd', 'shift'] }])
  })

  test('turn one typed character into a shortcut', () => {
    expect(withHeld([{ type: 'type', text: 'L' }], ['cmd']).actions).toEqual([{ type: 'key', key: 'l', mods: ['cmd'] }])
    expect(withHeld([{ type: 'type', text: ' ' }], ['cmd']).actions).toEqual([{ type: 'key', key: 'space', mods: ['cmd'] }])
  })

  test('wait through what cannot take them', () => {
    const scroll = { type: 'scroll', x: 0, y: 0, dx: 0, dy: 1 } as const
    expect(withHeld([scroll], ['cmd'])).toEqual({ used: false, actions: [scroll] })
    expect(withHeld([{ type: 'type', text: 'hello' }], ['cmd']).used).toBe(false)
    expect(withHeld([{ type: 'click', x: 0, y: 0 }], []).used).toBe(false)
  })

  test('are used once', () => {
    const two = withHeld([{ type: 'key', key: 'a' }, { type: 'key', key: 'b' }], ['ctrl'])
    expect(two.actions[1]).toEqual({ type: 'key', key: 'b' })
  })

  test('one added character is told from an edit', () => {
    expect(typedOne('ab', 'abc')).toBe('c')
    expect(typedOne('', 'l')).toBe('l')
    expect(typedOne('ab', 'a')).toBe(null)
    expect(typedOne('ab', 'abcd')).toBe(null)
    expect(typedOne('ab', 'xbc')).toBe(null)
  })
})
