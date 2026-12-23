// Text a person reads, written inline instead of taken from the catalogue (N20), in the three apps: the
// web's components, the Mac's windows and the phone's screens. `bun scripts/strings/inline.ts` rewrites
// the baseline once a file has fewer.

import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join, relative } from 'node:path'

export const WEB_SRC = join(import.meta.dir, '..', '..', 'apps/hq-web/src')
export const DESKTOP_UI = join(import.meta.dir, '..', '..', 'apps/desktop/ui')
export const ANDROID_SRC = join(import.meta.dir, '..', '..', 'apps/android/app/src/main/kotlin')
export const BASELINE = join(WEB_SRC, 'strings/inline-baseline.json')
const SCANNED = ['components', 'routes']
const WHOLLY_INTERPOLATED = /^\$\{.*\}$/

/** JSX text and literal title, aria-label and placeholder props. */
export function inlineStrings(source: string): string[] {
  const found: string[] = []
  for (const m of source.matchAll(/>\s*([^<>{}\n]*[A-Za-z]{2,}[^<>{}\n]*?)\s*</g)) found.push(m[1].trim())
  for (const m of source.matchAll(/\b(?:title|aria-label|placeholder)="([^"]*[A-Za-z]{2,}[^"]*)"/g)) {
    // Markup built as a string whose value is one interpolation (`${t('key')}`) takes its words from the catalogue.
    if (!WHOLLY_INTERPOLATED.test(m[1])) found.push(m[1])
  }
  return found
}

/** A string literal in code that reads as words: a sentence, or a single word given to something a person reads. */
export function desktopInlineStrings(source: string): string[] {
  const code = source.replace(/^\s*(\/\/|\*|\/\*).*$/gm, '')
  const found = new Map<number, string>()
  const keep = (at: number, text: string) => {
    const words = text.replace(/\$\{[^}]*\}/g, '')
    if (/[A-Za-z]{2,}/.test(words) && !/^[a-z0-9 _-]+$/.test(text)) found.set(at, text)
  }
  // Two words in a row: a sentence, wherever it goes.
  for (const m of code.matchAll(/(['`])((?:(?!\1)[^\\\n]|\\.)*?)\1/g)) {
    if (/[A-Za-z]{2,} [a-z]{2,}/.test(m[2])) keep(m.index + 1, m[2])
  }
  // One word is enough where it is plainly shown.
  const shown = /(?:textContent\s*=|\.title\s*=|placeholder\s*=|\blabel:|\btitle:|'aria-label'[:,])\s*(['`])([A-Z](?:(?!\1)[^\\\n]|\\.)*?)\1/g
  for (const m of code.matchAll(shown)) keep(m.index + m[0].length - m[2].length - 1, m[2])
  return [...found.entries()].sort((a, b) => a[0] - b[0]).map(([, text]) => text)
}

/** `Text("…")` and the labels the phone's composables take, once the interpolated parts are gone. */
export function androidInlineStrings(source: string): string[] {
  const code = source.replace(/^\s*(\/\/|\*|\/\*).*$/gm, '')
  const shown = /(?:\bText\(\s*|\b(?:contentDescription|title|label|placeholder)\s*=\s*)"((?:[^"\\\n]|\\.)*)"/g
  return [...code.matchAll(shown)]
    .map((m) => m[1])
    .filter((text) => /[A-Za-z]{2,}/.test(text.replace(/\$\{[^}]*\}|\$\w+|\\u[0-9a-fA-F]{4}/g, '')))
}

function sources(dir: string, wanted: (path: string) => boolean): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) return ['fonts', 'dev', 'dist', 'node_modules'].includes(name) ? [] : sources(p, wanted)
    return wanted(p) ? [p] : []
  })
}

/** Inline strings per file: the web by its path under `src`, the other two under `desktop/` and `android/`. */
export function inlineCounts(): Record<string, number> {
  const out: Record<string, number> = {}
  const count = (key: string, found: string[]) => {
    if (found.length) out[key] = found.length
  }
  for (const dir of SCANNED) {
    for (const file of sources(join(WEB_SRC, dir), (p) => p.endsWith('.tsx') && !p.endsWith('.test.tsx'))) {
      count(relative(WEB_SRC, file), inlineStrings(readFileSync(file, 'utf8')))
    }
  }
  for (const file of sources(DESKTOP_UI, (p) => p.endsWith('.html') || (p.endsWith('.ts') && !p.endsWith('.test.ts')))) {
    const text = readFileSync(file, 'utf8')
    // `data-t-title="key"` names a catalogue key, so it is not a title someone reads.
    const found = file.endsWith('.html') ? inlineStrings(text.replace(/\sdata-t[\w-]*="[^"]*"/g, '')) : desktopInlineStrings(text)
    count(`desktop/${relative(DESKTOP_UI, file)}`, found)
  }
  for (const file of sources(ANDROID_SRC, (p) => p.endsWith('.kt') && !p.endsWith('.gen.kt'))) {
    count(`android/${relative(ANDROID_SRC, file)}`, androidInlineStrings(readFileSync(file, 'utf8')))
  }
  return out
}

if (import.meta.main) {
  const counts = inlineCounts()
  writeFileSync(BASELINE, `${JSON.stringify(counts, null, 2)}\n`)
  console.log(`${Object.values(counts).reduce((a, b) => a + b, 0)} inline strings in ${Object.keys(counts).length} files.`)
}
