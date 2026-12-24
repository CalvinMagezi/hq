import { readFileSync } from 'node:fs'
import { Glob } from 'bun'
import { expect, test } from 'bun:test'

const SRC = new URL('..', import.meta.url).pathname
const files = (pattern: string, base = SRC) => [...new Glob(pattern).scanSync(base)].map((f) => `${base}/${f}`)
const read = (f: string) => readFileSync(f, 'utf8')

/** Class names the code puts together from parts, by the part that is written out. */
const BUILT = [/^is-(quiet|working)$/, /^su-(size|sp|tr)-/, /^su-two-column$/]
/** Kept for the desktop window, which loads aligned-ui.css too. */
const DESKTOP = ['../desktop/ui/index.html', '../desktop/ui/style.css', '../../crates/hq-desktop/src/window.rs']

test('every class the styles name is used by a page', () => {
  const code = [...files('**/*.{ts,tsx}').filter((f) => !/\.test\.|\.gen\./.test(f)), ...files('../desktop/ui/src/**/*.ts', `${SRC}/..`), ...DESKTOP.map((f) => `${SRC}/../${f}`)].map(read).join('\n')
  const words = new Set(code.match(/[A-Za-z_][\w-]*/g))
  const unused = new Set<string>()
  for (const file of files('**/*.css')) {
    const rules = read(file).replace(/\/\*[\s\S]*?\*\//g, '')
    for (const [, selector] of rules.matchAll(/([^{}]+)\{/g)) {
      for (const [, name] of selector.matchAll(/\.([A-Za-z_][\w-]*)/g)) {
        if (!words.has(name) && !BUILT.some((b) => b.test(name))) unused.add(`${name} (${file.split('/').pop()})`)
      }
    }
  }
  expect([...unused].sort()).toEqual([])
})
