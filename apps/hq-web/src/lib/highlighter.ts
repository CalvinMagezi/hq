// The one code highlighter, for chat replies and the file viewer, loaded the first time code is shown.
// Only the languages listed here are built in. Importing from 'shiki' itself puts every grammar it has
// (about 9 MB) into the web build and so into the phone app. Its regex engine is plain JavaScript: the
// Oniguruma one is a 600 KB WebAssembly file, a download and a compile on the way to the first reply, and
// for these languages the two engines colour code the same.
import type { HighlighterCore } from 'shiki/core'

const THEME = 'vitesse-dark'
/** Each entry also answers to the grammar's own short names (ts, js, sh, yml, md, py, rs). */
const LANGS = () => [
  import('shiki/langs/javascript.mjs'),
  import('shiki/langs/typescript.mjs'),
  import('shiki/langs/tsx.mjs'),
  import('shiki/langs/jsx.mjs'),
  import('shiki/langs/json.mjs'),
  import('shiki/langs/yaml.mjs'),
  import('shiki/langs/bash.mjs'),
  import('shiki/langs/markdown.mjs'),
  import('shiki/langs/python.mjs'),
  import('shiki/langs/go.mjs'),
  import('shiki/langs/rust.mjs'),
  import('shiki/langs/html.mjs'),
  import('shiki/langs/css.mjs'),
  import('shiki/langs/sql.mjs'),
]
// Streaming re-renders a reply on every flush; a block that did not change is not coloured again.
const CACHE_MAX = 200

let loaded: HighlighterCore | null = null
let loading: Promise<HighlighterCore | null> | null = null
const cache = new Map<string, string>()

/** The highlighter when it has loaded, so a render can use it without waiting. */
export function highlighterIfLoaded(): HighlighterCore | null {
  return loaded
}

/** Starts loading once; resolves null when the chunk cannot be had (offline, a stale build). */
export function loadHighlighter(): Promise<HighlighterCore | null> {
  if (loading) return loading
  loading = Promise.all([import('shiki/core'), import('shiki/engine/javascript')])
    .then(([{ createHighlighterCore }, { createJavaScriptRegexEngine }]) =>
      createHighlighterCore({
        themes: [import('shiki/themes/vitesse-dark.mjs')],
        langs: LANGS(),
        engine: createJavaScriptRegexEngine({ forgiving: true }),
      }),
    )
    .then((h) => (loaded = h))
    .catch((err) => {
      console.warn('highlighter: syntax colouring unavailable', err)
      return null
    })
  return loading
}

/** The theme's faint colours, lifted until they read on this app's code background (4.5 to 1). Keys are lower case for shiki. */
const READABLE = {
  '#758575dd': '#9aa89a',
  '#666666': '#9a9a9a',
  '#4d9375': '#5da994',
  '#c98a7d77': '#c98a7d',
  '#b8a96577': '#b8a965',
  '#6872ab': '#8f98cc',
  '#c4704f': '#d08564',
}

/** The coloured block for `code`, or null when the highlighter is not loaded or does not know the language. */
export function highlightCode(code: string, lang: string): string | null {
  if (!loaded) return null
  const key = `${lang}\u0000${code}`
  const hit = cache.get(key)
  if (hit !== undefined) return hit
  try {
    const html = loaded.codeToHtml(code, { lang: lang || 'text', theme: THEME, colorReplacements: READABLE })
    if (cache.size >= CACHE_MAX) cache.delete(cache.keys().next().value as string)
    cache.set(key, html)
    return html
  } catch {
    return null
  }
}
