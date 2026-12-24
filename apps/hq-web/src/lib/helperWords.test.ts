import { expect, test } from 'bun:test'
import { clearHelperWords, helperWords, setHelperWords } from './helperWords'

test('words typed for a helper stay with that helper until sent or cleared', () => {
  setHelperWords('one', 'try the other branch')
  expect(helperWords('one')).toBe('try the other branch')
  expect(helperWords('two')).toBe('')
  setHelperWords('one', '')
  expect(helperWords('one')).toBe('')
  setHelperWords('two', 'stop')
  clearHelperWords()
  expect(helperWords('two')).toBe('')
})
