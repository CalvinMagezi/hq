// Writes the colours in apps/tokens/tokens.yaml into the web's CSS, the Mac Terminals CSS and the phone apps' Kotlin.
// `bun scripts/tokens/build.ts` writes them; `--check` fails when one is out of date.
// In a CSS file only the lines between `/* tokens:start <set> */` and `/* tokens:end */` are written.

import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const ROOT = join(import.meta.dir, '..', '..')
export const TOKENS = join(ROOT, 'apps/tokens/tokens.yaml')
export const WEB_CSS = join(ROOT, 'apps/hq-web/src/styles/aligned-ui.css')
export const TERMINALS_CSS = join(ROOT, 'apps/desktop/ui/terminals.css')
export const KOTLIN_OUT: [string, string][] = [
  [join(ROOT, 'apps/android/app/src/main/kotlin/example/hq/spike/ui/theme/Palette.gen.kt'), 'example.hq.spike.ui.theme'],
  [join(ROOT, 'apps/android', 'home', 'src/main/kotlin/online/agenthq/home', 'Palette.gen.kt'), 'online.agenthq.home'],
  [join(ROOT, 'apps/android/keys/src/main/kotlin/online/agenthq/keys/Palette.gen.kt'), 'online.agenthq.keys'],
]

const NAME = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/
const HEX = /^#[0-9A-F]{6}$/
const COLOUR = /^(#[0-9A-F]{6}|rgba\([0-9.,]+\))$/

export type Set = Record<string, string>
export interface Tokens { dark: Set; light: Set; terminals: Set }

/** Reads and checks the file: kebab-case names, upper-case hex, and terminal names that point at a dark colour. */
export function load(text = readFileSync(TOKENS, 'utf8')): Tokens {
  const raw = Bun.YAML.parse(text) as Partial<Tokens>
  const out = { dark: raw.dark ?? {}, light: raw.light ?? {}, terminals: raw.terminals ?? {} }
  for (const [set, values] of Object.entries(out)) {
    for (const [name, value] of Object.entries(values)) {
      if (!NAME.test(name)) throw new Error(`${set}.${name}: names are kebab-case`)
      if (typeof value === 'string' && COLOUR.test(value)) continue
      if (set === 'terminals' && typeof value === 'string' && value in out.dark) continue
      throw new Error(`${set}.${name}: ${value} is not a colour (#RRGGBB upper case, rgba(), or in terminals a dark name)`)
    }
  }
  for (const name of Object.keys(out.light)) {
    if (!(name in out.dark)) throw new Error(`light.${name}: no dark colour has that name`)
  }
  return out
}

function cssLines(values: Set, dark: Set): string {
  return Object.entries(values)
    .map(([name, value]) => `  --${name}:${dark[value] ?? value};\n`)
    .join('')
}

/** `css` with the lines of the region for `set` replaced. */
export function fill(css: string, set: string, lines: string): string {
  const start = `/* tokens:start ${set} */\n`
  const from = css.indexOf(start)
  const to = from < 0 ? -1 : css.indexOf('  /* tokens:end */', from)
  if (to < 0) throw new Error(`no tokens:start ${set} and tokens:end in the stylesheet`)
  return css.slice(0, from + start.length) + lines + css.slice(to)
}

const camel = (name: string) => name.replace(/-([a-z0-9])/g, (_m, c: string) => c.toUpperCase())

export function kotlinFile(t: Tokens, pkg: string): string {
  const vals = Object.entries(t.dark)
    .filter(([, value]) => HEX.test(value))
    .map(([name, value]) => `    val ${camel(name)} = Color(0xFF${value.slice(1)})\n`)
    .join('')
  return `// Generated from apps/tokens/tokens.yaml by scripts/tokens/build.ts. Do not edit.
package ${pkg}

import androidx.compose.ui.graphics.Color

internal object Palette {
${vals}}
`
}

/** Every file the tokens are written into, with what it should hold. */
export function outputs(t: Tokens = load()): [string, string][] {
  const web = fill(fill(readFileSync(WEB_CSS, 'utf8'), 'dark', cssLines(t.dark, t.dark)), 'light', cssLines(t.light, t.dark))
  const terminals = fill(readFileSync(TERMINALS_CSS, 'utf8'), 'terminals', cssLines(t.terminals, t.dark))
  return [
    [WEB_CSS, web],
    [TERMINALS_CSS, terminals],
    ...KOTLIN_OUT.map(([path, pkg]): [string, string] => [path, kotlinFile(t, pkg)]),
  ]
}

function main() {
  const all = outputs()
  const stale = all.filter(([p, text]) => !existsSync(p) || readFileSync(p, 'utf8') !== text)
  if (process.argv.includes('--check')) {
    if (stale.length) {
      console.error(`Out of date: ${stale.map(([p]) => p).join(', ')}. Run bun scripts/tokens/build.ts`)
      process.exit(1)
    }
    return
  }
  for (const [p, text] of stale) writeFileSync(p, text)
  console.log(`Wrote ${stale.length} of ${all.length} files.`)
}

if (import.meta.main) main()
