import { describe, expect, test } from 'bun:test'
import { ICONS } from './icons'

describe('the icons', () => {
  test('each is made of path strings that start by moving the pen', () => {
    for (const [name, paths] of Object.entries(ICONS)) {
      expect(paths.length, name).toBeGreaterThan(0)
      for (const d of paths) expect(d, name).toMatch(/^M[-\d. ]/)
    }
  })
})
