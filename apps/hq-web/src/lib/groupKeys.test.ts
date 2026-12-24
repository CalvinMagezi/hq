import { expect, test } from 'bun:test'
import { groupStep } from './groupKeys'

test('arrows step through tabs sideways and through choices any way', () => {
  expect(groupStep('tab', 'ArrowRight')).toBe(1)
  expect(groupStep('tab', 'ArrowLeft')).toBe(-1)
  expect(groupStep('tab', 'ArrowDown')).toBe(0)
  expect(groupStep('radio', 'ArrowDown')).toBe(1)
  expect(groupStep('radio', 'ArrowUp')).toBe(-1)
})

test('other keys and other controls are left alone', () => {
  expect(groupStep('button', 'ArrowRight')).toBe(0)
  expect(groupStep(null, 'ArrowRight')).toBe(0)
  expect(groupStep('radio', 'Enter')).toBe(0)
})
