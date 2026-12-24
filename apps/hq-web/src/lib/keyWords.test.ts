import { expect, test } from 'bun:test'
import { keyWords } from './keyWords'

test('a Mac reads the key it has, where that key works', () => {
  expect(keyWords('Ctrl K', true)).toBe('⌘ K')
  expect(keyWords('Ctrl Enter to save', true)).toBe('⌘ Enter to save')
  expect(keyWords('Ctrl Alt N', true)).toBe('Ctrl Option N')
  expect(keyWords('Ctrl Shift O', true)).toBe('Ctrl Shift O')
})

test('every other keyboard reads the words as written', () => {
  expect(keyWords('Ctrl K', false)).toBe('Ctrl K')
})
