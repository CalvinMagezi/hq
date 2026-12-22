import { expect, test } from 'bun:test'
import type { MouseEvent } from 'react'
import { peekOnClick } from './peek'

const click = (over: Partial<MouseEvent> = {}) => {
  let stopped = false
  const event = { button: 0, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, defaultPrevented: false, preventDefault: () => (stopped = true), ...over }
  peekOnClick({ kind: 'task', id: 't1' })(event as unknown as MouseEvent)
  return stopped
}

test('a plain click peeks instead of leaving the page', () => {
  expect(click()).toBe(true)
})

test('a click for a new tab or window still follows the link', () => {
  expect(click({ metaKey: true })).toBe(false)
  expect(click({ ctrlKey: true })).toBe(false)
  expect(click({ button: 1 })).toBe(false)
})
