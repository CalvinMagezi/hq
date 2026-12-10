import { expect, test } from 'bun:test'
import { scrolledUp } from './jump'

test('the jump button shows only above the bottom', () => {
  expect(scrolledUp(100, 100)).toBe(false)
  expect(scrolledUp(40, 100)).toBe(true)
  expect(scrolledUp(0, 0)).toBe(false)
})
