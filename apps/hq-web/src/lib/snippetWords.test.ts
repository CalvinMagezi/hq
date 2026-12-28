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

test('a note reads without its marks: headings, boxes, links and table bars', () => {
  expect(snippetWords('# Feed plan Napier grass. | Day | Napier (kg) | |---|---| | Mon | 40 |')).toBe('Feed plan Napier grass. · Day · Napier (kg) · Mon · 40')
  expect(snippetWords('## Jobs - [ ] Order the **mineral** lick - [x] Repair the trough, see [[Vet visits|the vet]]')).toBe('Jobs Order the mineral lick Repair the trough, see the vet')
})

test('a single bar and a hashtag are words', () => {
  expect(snippetWords('cat a | grep #feed')).toBe('cat a | grep #feed')
})
