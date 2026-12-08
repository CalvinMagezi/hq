import { expect, test } from 'bun:test'
import { resultText } from './find'

test('the count under the find box', () => {
  expect(resultText(0, -1, false)).toBe('')
  expect(resultText(0, -1, true)).toBe('No results')
  expect(resultText(12, 2, true)).toBe('3 of 12')
  expect(resultText(1000, -1, true)).toBe('1000+')
})
