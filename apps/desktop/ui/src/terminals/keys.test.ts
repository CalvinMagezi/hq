import { describe, expect, test } from 'bun:test'
import { type KeyLike, macKeyAction } from './keys'

const key = (k: string, mods: Partial<KeyLike> = {}): KeyLike => ({
  type: 'keydown', key: k, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...mods,
})

describe('macKeyAction', () => {
  test('Cmd and the arrows move to the ends of the line', () => {
    expect(macKeyAction(key('ArrowLeft', { metaKey: true }))).toEqual({ send: '\x01' })
    expect(macKeyAction(key('ArrowRight', { metaKey: true }))).toEqual({ send: '\x05' })
  })
  test('Cmd Backspace deletes to the start of the line, Cmd K clears', () => {
    expect(macKeyAction(key('Backspace', { metaKey: true }))).toEqual({ send: '\x15' })
    expect(macKeyAction(key('k', { metaKey: true }))).toEqual({ clear: true })
  })
  test('Cmd End and Cmd Home scroll to the ends of the scrollback', () => {
    expect(macKeyAction(key('End', { metaKey: true }))).toEqual({ scroll: 'bottom' })
    expect(macKeyAction(key('Home', { metaKey: true }))).toEqual({ scroll: 'top' })
  })
  test('Option and the arrows move by word, as in Terminal and Ghostty', () => {
    expect(macKeyAction(key('ArrowLeft', { altKey: true }))).toEqual({ send: '\x1bb' })
    expect(macKeyAction(key('ArrowRight', { altKey: true }))).toEqual({ send: '\x1bf' })
  })
  test('the app\'s own Option+Cmd+arrow keys, shifted keys and key-ups are left alone', () => {
    expect(macKeyAction(key('ArrowLeft', { metaKey: true, altKey: true }))).toBeNull()
    expect(macKeyAction(key('ArrowLeft', { metaKey: true, shiftKey: true }))).toBeNull()
    expect(macKeyAction(key('ArrowLeft', { altKey: true, shiftKey: true }))).toBeNull()
    expect(macKeyAction({ ...key('ArrowLeft', { metaKey: true }), type: 'keyup' })).toBeNull()
    expect(macKeyAction(key('c', { metaKey: true }))).toBeNull()
    expect(macKeyAction(key('ArrowLeft'))).toBeNull()
  })
})
