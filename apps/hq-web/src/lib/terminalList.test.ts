import { expect, test } from 'bun:test'
import { readableNote } from './terminalList'

test('the transport error is not shown to the owner, a computer\'s own words are', () => {
  expect(readableNote("host 'native' unreachable: host unreachable: it has not been started on this computer yet (no operator token)")).toBeNull()
  expect(readableNote('host unreachable: connection refused')).toBeNull()
  expect(readableNote('HQ on that computer is too old to show its terminals. Update HQ there.')).toBe('HQ on that computer is too old to show its terminals. Update HQ there.')
  expect(readableNote(null)).toBeNull()
})
