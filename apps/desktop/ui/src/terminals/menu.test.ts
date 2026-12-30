import { describe, expect, test } from 'bun:test'
import { menuStep } from './menu'

describe('arrow keys in the right-click menu', () => {
  test('go round, starting from the end the key points away from', () => {
    expect(menuStep('ArrowDown', -1, 3)).toBe(0)
    expect(menuStep('ArrowDown', 2, 3)).toBe(0)
    expect(menuStep('ArrowUp', -1, 3)).toBe(2)
    expect(menuStep('ArrowUp', 2, 3)).toBe(1)
    expect(menuStep('Home', 2, 3)).toBe(0)
    expect(menuStep('End', 0, 3)).toBe(2)
  })

  test('leave other keys alone', () => {
    expect(menuStep('Enter', 0, 3)).toBeUndefined()
    expect(menuStep('a', 0, 3)).toBeUndefined()
  })
})
