// Builds the web's and the phone's strings from apps/strings/en.yaml (decisions.md N19).
// `bun scripts/strings/build.ts` writes both files; `--check` fails when either is out of date.

import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const ROOT = join(import.meta.dir, '..', '..')
export const CATALOGUE = join(ROOT, 'apps/strings/en.yaml')
export const WEB_OUT = join(ROOT, 'apps/hq-web/src/strings/en.gen.ts')
export const ANDROID_OUT = join(ROOT, 'apps/android/app/src/main/res/values/strings_catalogue.xml')

const KEY = /^[a-z][a-z0-9_]*$/
const PLACEHOLDER = /\{([a-z][a-z0-9_]*)\}/g
/** Anything in braces that looks like a name, so one the apps would print as it stands is refused. */
const NAME_IN_BRACES = /\{(\w+)\}/g
const PLURAL_FORMS = new Set(['zero', 'one', 'two', 'few', 'many', 'other'])

export const ANDROID_STEPS_OUT = join(ROOT, 'apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/StepStrings.gen.kt')

export type Entry = string | Record<string, string>
export type Catalogue = Record<string, Entry>

function checkNames(key: string, s: string) {
  for (const [, name] of s.matchAll(NAME_IN_BRACES)) if (!KEY.test(name)) throw new Error(`${key}: {${name}} is never filled in, names are snake_case`)
}

/** Reads and checks the catalogue: snake_case keys and names, plurals with an `other` form, no fragments. */
export function load(text = readFileSync(CATALOGUE, 'utf8')): Catalogue {
  // YAML keeps the last of two lines with one name, so the first person's words would vanish without a sound.
  const names = [...text.matchAll(/^([a-z0-9_]+):/gim)].map((m) => m[1])
  const twice = names.filter((name, i) => names.indexOf(name) !== i)
  if (twice.length > 0) throw new Error(`en.yaml has these names twice: ${twice.join(', ')}`)
  const raw = Bun.YAML.parse(text) as Record<string, unknown>
  const out: Catalogue = {}
  for (const [key, value] of Object.entries(raw ?? {})) {
    if (!KEY.test(key)) throw new Error(`${key}: keys are snake_case`)
    if (typeof value === 'string') {
      checkNames(key, value)
      out[key] = value
      continue
    }
    if (!value || typeof value !== 'object') throw new Error(`${key}: a sentence or a plural map`)
    const forms = value as Record<string, unknown>
    for (const [form, s] of Object.entries(forms)) {
      if (!PLURAL_FORMS.has(form) || typeof s !== 'string') throw new Error(`${key}.${form}: not a plural form`)
      checkNames(key, s)
    }
    if (typeof forms.other !== 'string') throw new Error(`${key}: a plural needs an other form`)
    out[key] = forms as Record<string, string>
  }
  return out
}

export function placeholders(s: string): string[] {
  return [...new Set([...s.matchAll(PLACEHOLDER)].map((m) => m[1]))]
}

/** Where the web app and HQ Hub read their words; the web file carries only the keys these name. */
const WEB_SOURCES = [join(ROOT, 'apps/hq-web/src'), join(ROOT, 'apps/desktop/ui/src'), join(ROOT, 'apps/desktop/ui/terminals.html'), join(ROOT, 'apps/desktop/ui/talk.html')]
const SOURCE_FILE = /\.(ts|tsx|html)$/

function sourceText(dirs: string[]): string {
  const out: string[] = []
  const walk = (dir: string) => {
    if (!existsSync(dir)) return
    if (statSync(dir).isFile()) return void out.push(readFileSync(dir, 'utf8'))
    for (const name of readdirSync(dir)) {
      const path = join(dir, name)
      if (statSync(path).isDirectory()) walk(path)
      else if (SOURCE_FILE.test(name) && path !== WEB_OUT) out.push(readFileSync(path, 'utf8'))
    }
  }
  dirs.forEach(walk)
  return out.join('\n')
}

interface NamedKeys {
  /** Keys written out in quotes. */
  whole: Set<string>
  /** Prefixes the code builds keys from: `note_export_${f}` or 'note_export_' + f. */
  prefixes: Set<string>
}

/** Every key and key prefix the code names, in one pass: searching the whole source once per key took 25 seconds. */
function namedKeys(code: string): NamedKeys {
  // The closing quote is only looked at, so it can open the next match.
  const whole = new Set([...code.matchAll(/(['"`])(?=([a-z][a-z0-9_]*)\1)/g)].map((m) => m[2]))
  const prefixes = new Set([...code.matchAll(/`([a-z][a-z0-9_]*_)\$\{|(['"])(?=([a-z][a-z0-9_]*_)\2 \+)/g)].map((m) => m[1] ?? m[3]))
  return { whole, prefixes }
}

function isNamed(key: string, { whole, prefixes }: NamedKeys): boolean {
  if (whole.has(key)) return true
  const parts = key.split('_')
  return parts.some((_, i) => i > 0 && prefixes.has(`${parts.slice(0, i).join('_')}_`))
}

/** The web's share of the catalogue: the phone's own sentences stay out of the page and the worker. */
export function webKeys(cat: Catalogue, code: string = sourceText(WEB_SOURCES)): Catalogue {
  const named = namedKeys(code)
  return Object.fromEntries(Object.entries(cat).filter(([k]) => isNamed(k, named)))
}

export function webFile(cat: Catalogue): string {
  const lines = Object.entries(cat).map(([k, v]) => `  ${k}: ${JSON.stringify(v)},`)
  return `// Generated by scripts/strings/build.ts from apps/strings/en.yaml. Do not edit.\nexport const en = {\n${lines.join('\n')}\n} as const\n`
}

/** Android string resources: `{name}` becomes `%N$s` in order of first use, apostrophes escaped. */
function androidText(s: string): string {
  const order = placeholders(s)
  // A sentence with a blank is filled as a format, where a bare percent sign throws; one without is shown as it is.
  const escaped = (order.length ? s.replace(/%/g, '%%') : s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/\\/g, '\\\\')
    .replace(/'/g, "\\'")
    .replace(/"/g, '\\"')
    .replace(/@/g, '\\@')
    .replace(/\?/g, '\\?')
  return escaped.replace(PLACEHOLDER, (_m, name: string) => `%${order.indexOf(name) + 1}$s`)
}

export function androidFile(cat: Catalogue): string {
  const body = Object.entries(cat).map(([k, v]) => {
    if (typeof v === 'string') return `    <string name="${k}">${androidText(v)}</string>`
    const items = Object.entries(v).map(([form, s]) => `        <item quantity="${form}">${androidText(s)}</item>`)
    return `    <plurals name="${k}">\n${items.join('\n')}\n    </plurals>`
  })
  return `<?xml version="1.0" encoding="utf-8"?>\n<!-- Generated by scripts/strings/build.ts from apps/strings/en.yaml. Do not edit. -->\n<resources>\n${body.join('\n')}\n</resources>\n`
}

/**
 * The phone's lookup from the key HQ sends with a tool step (crates/hq-core/src/step_words.rs) to its done and running
 * sentences, with the order the names go in. A map in code, so resource shrinking keeps the sentences.
 */
export function androidStepsFile(cat: Catalogue): string {
  const rows = Object.entries(cat).flatMap(([key, done]) => {
    if (!key.startsWith('step_') || typeof done !== 'string') return []
    const running = cat[`live_${key}`]
    if (typeof running !== 'string') return []
    const order = placeholders(done)
    if (order.join() !== placeholders(running).join()) throw new Error(`live_${key}: names in a different order from ${key}`)
    const names = order.map((n) => `"${n}"`).join(', ')
    const params = names ? `listOf(${names})` : 'emptyList()'
    return [`    "${key.slice('step_'.length)}" to StepRes(R.string.${key}, R.string.live_${key}, ${params}),`]
  })
  return `// Generated by scripts/strings/build.ts from apps/strings/en.yaml. Do not edit.
package example.hq.spike.ui.chat

import example.hq.spike.R

internal class StepRes(val done: Int, val running: Int, val params: List<String>)

internal val STEP_STRINGS: Map<String, StepRes> = mapOf(
${rows.join('\n')}
)
`
}

function main() {
  const cat = load()
  const outputs: [string, string][] = [
    [WEB_OUT, webFile(webKeys(cat))],
    [ANDROID_OUT, androidFile(cat)],
    [ANDROID_STEPS_OUT, androidStepsFile(cat)],
  ]
  if (process.argv.includes('--check')) {
    const stale = outputs.filter(([p, text]) => !existsSync(p) || readFileSync(p, 'utf8') !== text)
    if (stale.length) {
      console.error(`Out of date: ${stale.map(([p]) => p).join(', ')}. Run bun scripts/strings/build.ts`)
      process.exit(1)
    }
    return
  }
  for (const [p, text] of outputs) writeFileSync(p, text)
  console.log(`Wrote ${Object.keys(cat).length} strings to the web and the phone.`)
}

if (import.meta.main) main()
