import { describe, expect, test } from 'bun:test'
import { scrollToShow } from './inview'

describe('scrolling an item into view', () => {
  test('an item already in view changes nothing', () => {
    expect(scrollToShow(100, 200, 150, 30)).toBe(100)
    expect(scrollToShow(0, 200, 170, 30)).toBe(0)
  })
  test('one above the box scrolls up to it', () => {
    expect(scrollToShow(100, 200, 60, 30)).toBe(60)
  })
  test('one below the box scrolls down just enough', () => {
    expect(scrollToShow(0, 200, 300, 30)).toBe(130)
  })
  test('one taller than the box lines up at its top, and never above zero', () => {
    expect(scrollToShow(0, 100, 40, 150)).toBe(40)
    expect(scrollToShow(50, 100, -5, 20)).toBe(0)
  })
})
