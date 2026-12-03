import { expect, test } from 'bun:test'
import { askState, askText, cardLines, type NoteAsk } from './askFromNote'
import type { ThreadMessage } from '~/store/threadStore'

const msg = (role: 'user' | 'assistant', content: string, createdAt: number, id = `${role}-${createdAt}`): ThreadMessage => ({
  messageId: id,
  threadId: 't1',
  role,
  content,
  createdAt,
})

const ask: NoteAsk = { text: askText('Notebooks/Plan.md', 'What is left to do?'), words: 'What is left to do?', threadId: 't1', sentAt: 1_000_000 }

test('the message names the note in backticks, then the words', () => {
  expect(askText('Notebooks/Plan.md', '  What is left?  ')).toBe('`Notebooks/Plan.md`\n\nWhat is left?')
})

test('until HQ answers the card is working and shows what HQ has written so far', () => {
  const messages = [msg('user', ask.text, 1_000_050)]
  expect(askState(ask, messages, null)).toEqual({ working: true, reply: '' })
  expect(askState(ask, messages, 'Two items')).toEqual({ working: true, reply: 'Two items' })
})

test('the reply is the first assistant message after the question', () => {
  const messages = [
    msg('user', 'earlier', 1_000),
    msg('assistant', 'earlier answer', 2_000),
    msg('user', ask.text, 1_000_050),
    msg('assistant', 'Two items are left.', 1_002_000),
  ]
  expect(askState(ask, messages, null)).toEqual({ working: false, reply: 'Two items are left.' })
})

test('an older identical question is not taken for this one', () => {
  const messages = [msg('user', ask.text, 1_000), msg('assistant', 'old answer', 2_000)]
  expect(askState(ask, messages, null).working).toBe(true)
})

test('a device clock a little ahead of the server still finds the question', () => {
  const messages = [msg('user', ask.text, 999_500), msg('assistant', 'Done.', 1_001_000)]
  expect(askState(ask, messages, null)).toEqual({ working: false, reply: 'Done.' })
})

test('the card shows six lines and says when there are more', () => {
  const long = Array.from({ length: 9 }, (_, i) => `line ${i + 1}`).join('\n')
  const { lines, more } = cardLines(long)
  expect(lines).toHaveLength(6)
  expect(more).toBe(true)
  expect(cardLines('one\n\n\n\ntwo')).toEqual({ lines: ['one', '', 'two'], more: false })
})
