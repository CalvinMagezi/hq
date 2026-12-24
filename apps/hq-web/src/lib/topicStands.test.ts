import { expect, test } from 'bun:test'
import { standsLine, standsMarkdown } from './topicStands'

test('message refs go, the words and the list stay', () => {
  expect(standsMarkdown('- Chose the mill in town because it is near (m:1a2b3c4d).\n- `Open:` pay the deposit [m:0f0f0f0f, m:1a2b3c4d]')).toBe(
    '- Chose the mill in town because it is near.\n- `Open:` pay the deposit',
  )
  expect(standsMarkdown('Asked in m:1a2b3c4d and agreed.')).toBe('Asked in and agreed.')
})

test('code and look-alikes are left alone', () => {
  for (const s of ['run `git show m:1a2b3c4d`', 'The room:beef booking', 'It is 12 m: far']) expect(standsMarkdown(s)).toBe(s)
})

test('a card line is plain words', () => {
  expect(standsLine('## **Waiting** on the landlord (m:1a2b3c4d)')).toBe('Waiting on the landlord')
  expect(standsLine(null)).toBe('')
})
