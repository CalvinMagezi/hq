import { expect, test } from 'bun:test'
import { Glob } from 'bun'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

// A hook after `||`, `&&` or `?` runs only sometimes, which crashes React when the condition flips.
const CONDITIONAL_HOOK = /(\|\||&&|\s\?)\s*!*\(?\s*use[A-Z]\w*\(/

test('no hook is called behind a short-circuit or a ternary', () => {
  const root = join(import.meta.dir, '..')
  const found: string[] = []
  for (const file of new Glob('**/*.{ts,tsx}').scanSync(root)) {
    if (file.includes('.test.')) continue
    readFileSync(join(root, file), 'utf8')
      .split('\n')
      .forEach((line, i) => {
        if (CONDITIONAL_HOOK.test(line) && !line.trim().startsWith('//')) found.push(`${file}:${i + 1}`)
      })
  }
  expect(found).toEqual([])
})
