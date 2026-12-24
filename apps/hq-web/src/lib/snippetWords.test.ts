import { expect, test } from 'bun:test'
import { snippetWords } from './snippetWords'

test('a match on the tags line reads as words', () => {
  expect(snippetWords('tags: ["coffee", "plan"]')).toBe('Tagged coffee, plan')
  expect(snippetWords("tags: [coffee, 'plan']")).toBe('Tagged coffee, plan')
})

test('anything else is left as it is', () => {
  expect(snippetWords('Some words about tags: [x] here')).toBe('Some words about tags: [x] here')
  expect(snippetWords('tags: []')).toBe('tags: []')
})
