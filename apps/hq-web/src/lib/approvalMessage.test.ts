import { expect, test } from 'bun:test'
import { approvalMessage } from './approvalMessage'

test('quotes the first two lines of the message and says there is more', () => {
  const m = approvalMessage({ to: 'a@example.com', body: 'Hello,\n\nThe stock count is done.\nRegards' })
  expect(m).toEqual({ lines: ['Hello,', 'The stock count is done.'], more: true })
})

test('a short message has nothing more', () => {
  expect(approvalMessage({ text: 'On my way' })).toEqual({ lines: ['On my way'], more: false })
})

test('a call that carries no words has no message', () => {
  expect(approvalMessage({ path: 'Projects/Old plan.md' })).toBeNull()
  expect(approvalMessage({ body: '   \n ' })).toBeNull()
  expect(approvalMessage(null)).toBeNull()
  expect(approvalMessage(undefined)).toBeNull()
})

test('a non-text value is ignored', () => {
  expect(approvalMessage({ body: 42, message: { a: 1 } })).toBeNull()
})
