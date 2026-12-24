import { expect, test } from 'bun:test'
import { errorLine, plainError, plainWords } from './plainError'

test('a known system error becomes words', () => {
  expect(plainWords('/opt/example/bin/hq: No such file or directory (os error 2)')).toBe(
    '/opt/example/bin/hq: a file or folder HQ needs is not there',
  )
})

test('an unknown system error only loses its number', () => {
  expect(plainWords('Exec format error (os error 8)')).toBe('Exec format error')
})

test('an unreachable host says what to press', () => {
  const said = plainWords('host unreachable: No such file or directory (os error 2)')
  expect(said).toContain('Start it')
  expect(said).not.toContain('os error')
})

test('plain text is left alone', () => {
  expect(plainError('The terminals could not start.')).toBe('The terminals could not start.')
})

test('an error object and nothing at all both read as a sentence', () => {
  expect(plainError(new Error('Permission denied (os error 13)')).includes('os error')).toBe(false)
  expect(plainError({})).toBe('That did not work. Try again in a moment.')
  expect(plainError(undefined)).toBe('That did not work. Try again in a moment.')
})

test('an error on a line of its own starts with a capital, a path is left as it is', () => {
  expect(errorLine('could not save the layout')).toBe('Could not save the layout')
  expect(errorLine('/opt/example is not a folder on this computer')).toBe('/opt/example is not a folder on this computer')
})
