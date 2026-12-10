import { describe, expect, test } from 'bun:test'
import { ICONS } from './icons'

describe('the icons', () => {
  test('each is made of path strings that start by moving the pen', () => {
    for (const [name, strokes] of Object.entries(ICONS)) {
      expect(strokes.length, name).toBeGreaterThan(0)
      for (const [d] of strokes) expect(d, name).toMatch(/^M[-\d. ]/)
    }
  })

  test('every stroke is the upper or the lower part, so a two-tone icon colours all of it', () => {
    for (const [name, strokes] of Object.entries(ICONS)) {
      for (const [, part] of strokes) expect(['u', 'l'], name).toContain(part)
    }
  })
})
