import { describe, expect, test } from 'bun:test'
import { dropIndex } from './reorder'

describe('where a dragged item lands', () => {
  // Three other items, each 30 high: middles at 15, 45, 75.
  const mids = [15, 45, 75]
  test('above the first middle it goes first', () => {
    expect(dropIndex(mids, -20)).toBe(0)
    expect(dropIndex(mids, 10)).toBe(0)
  })
  test('between two it goes between them', () => {
    expect(dropIndex(mids, 20)).toBe(1)
    expect(dropIndex(mids, 60)).toBe(2)
  })
  test('past the last middle it goes last', () => {
    expect(dropIndex(mids, 80)).toBe(3)
    expect(dropIndex(mids, 5000)).toBe(3)
  })
  test('alone it stays at 0', () => {
    expect(dropIndex([], 123)).toBe(0)
  })
})
