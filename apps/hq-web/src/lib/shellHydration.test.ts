import { expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const read = (path: string) => readFileSync(join(import.meta.dir, '..', path), 'utf8')

// The shell is prerendered once, for `/`. What the frame draws from the address waits for hydration, or
// opening a note's link redraws the whole page and the rail never lights the place.
test('the frame follows the address only once hydrated', () => {
  const root = read('routes/__root.tsx')
  expect(root).toContain("const framePath = useHydrated() ? pathname : '/'")
  for (const use of ['placeTitle(framePath)', 'isCover(framePath)', 'inNote(framePath)']) expect(root).toContain(use)
  expect(read('components/Places.tsx')).toContain('<Fragment key={drawnFor}>')
})
