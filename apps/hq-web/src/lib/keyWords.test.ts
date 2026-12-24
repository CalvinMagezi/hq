import { expect, test } from 'bun:test'
import { findsChat, keyWords } from './keyWords'

test('a Mac reads the key it has, where that key works', () => {
  expect(keyWords('Ctrl K', true)).toBe('⌘ K')
  expect(keyWords('Ctrl Enter to save', true)).toBe('⌘ Enter to save')
  expect(keyWords('Ctrl Alt N', true)).toBe('Ctrl Option N')
  expect(keyWords('Ctrl Shift O', true)).toBe('Ctrl Shift O')
})

test('every other keyboard reads the words as written', () => {
  expect(keyWords('Ctrl K', false)).toBe('Ctrl K')
})

const key = (over: Partial<Parameters<typeof findsChat>[0]>) => ({ key: 'f', ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...over })

test('find is the key the computer uses for it', () => {
  expect(findsChat(key({ metaKey: true }), true)).toBe(true)
  expect(findsChat(key({ ctrlKey: true }), false)).toBe(true)
  // Ctrl F is the Mac's caret key, and Cmd Ctrl F its full screen.
  expect(findsChat(key({ ctrlKey: true }), true)).toBe(false)
  expect(findsChat(key({ ctrlKey: true, metaKey: true }), true)).toBe(false)
  expect(findsChat(key({ ctrlKey: true, shiftKey: true }), false)).toBe(false)
  expect(findsChat(key({ key: 'g', metaKey: true }), true)).toBe(false)
})
