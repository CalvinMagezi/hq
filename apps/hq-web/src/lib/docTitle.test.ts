import { expect, test } from 'bun:test'
import { cleanDetail, titleWithDetail } from './docTitle'

test('an open item leads the tab title, except inside the desktop app', () => {
  expect(titleWithDetail('Vault · HQ', 'long', false)).toBe('long · Vault · HQ')
  expect(titleWithDetail('Vault · HQ', 'long', true)).toBe('Vault · HQ')
  expect(titleWithDetail('Vault · HQ', null, false)).toBe('Vault · HQ')
})

test('a name is one short line', () => {
  expect(cleanDetail('  a\n b\t c ')).toBe('a b c')
  expect(cleanDetail('')).toBeNull()
  expect(cleanDetail(undefined)).toBeNull()
  expect(cleanDetail('x'.repeat(100))?.length).toBe(60)
})
