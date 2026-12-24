import { expect, test } from 'bun:test'
import { Foot, echoOf } from './foot'

const line = () => ({ textContent: '' as string | null, title: '' })

test('an error from the timed look goes as soon as a look works again', () => {
  const el = line()
  const foot = new Foot(el)
  foot.fail('look', 'no answer')
  expect(el.textContent).toBe('no answer')
  foot.ok('look')
  expect(el.textContent).toBe('')
})

test('what the person did is shown over the look, and a look that works leaves it alone', () => {
  const el = line()
  const foot = new Foot(el)
  foot.fail('look', 'no answer')
  foot.fail('press', 'could not close it')
  expect(el.textContent).toBe('could not close it')
  foot.ok('look')
  expect(el.textContent).toBe('could not close it')
  expect(el.title).toBe('could not close it')
  foot.ok('press')
  expect(el.textContent).toBe('')
  foot.dispose()
})

test('a note takes the place of the last error', () => {
  const el = line()
  const foot = new Foot(el)
  foot.fail('press', 'could not copy')
  foot.say('Copied')
  expect(el.textContent).toBe('Copied')
  foot.dispose()
})

test('a short line that was copied is said back, a page of output is not', () => {
  expect(echoOf(' /opt/example/app ')).toBe('/opt/example/app')
  expect(echoOf('one\ntwo')).toBeUndefined()
  expect(echoOf('x'.repeat(61))).toBeUndefined()
  expect(echoOf('  ')).toBeUndefined()
})
