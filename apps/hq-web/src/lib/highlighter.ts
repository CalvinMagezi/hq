// The code highlighter for chat replies, loaded the first time a reply holds a code block.
// Its regex engine is plain JavaScript: the Oniguruma one is a 600 KB WebAssembly file, a download and a
// compile on the way to the first reply, and for these languages the two engines colour code the same.
import type { BundledLanguage, Highlighter } from 'shiki'

const THEME = 'vitesse-dark'
const LANGS = ['javascript', 'typescript', 'tsx', 'json', 'bash', 'yaml', 'markdown', 'python']
// Streaming re-renders a reply on every flush; a block that did not change is not coloured again.
const CACHE_MAX = 200

let loaded: Highlighter | null = null
let loading: Promise<Highlighter | null> | null = null
const cache = new Map<string, string>()

/** The highlighter when it has loaded, so a render can use it without waiting. */
export function highlighterIfLoaded(): Highlighter | null {
  return loaded
}

/** Starts loading once; resolves null when the chunk cannot be had (offline, a stale build). */
export function loadHighlighter(): Promise<Highlighter | null> {
  if (loading) return loading
  loading = Promise.all([import('shiki'), import('shiki/engine/javascript')])
    .then(([{ createHighlighter }, { createJavaScriptRegexEngine }]) =>
      createHighlighter({ themes: [THEME], langs: LANGS, engine: createJavaScriptRegexEngine({ forgiving: true }) }),
    )
    .then((h) => (loaded = h))
    .catch((err) => {
      console.warn('highlighter: syntax colouring unavailable', err)
      return null
    })
  return loading
}

/** The coloured block for `code`, or null when the highlighter is not loaded or does not know the language. */
export function highlightCode(code: string, lang: string): string | null {
  if (!loaded) return null
  const key = `${lang}\u0000${code}`
  const hit = cache.get(key)
  if (hit !== undefined) return hit
  try {
    const html = loaded.codeToHtml(code, { lang: (lang || 'text') as BundledLanguage, theme: THEME })
    if (cache.size >= CACHE_MAX) cache.delete(cache.keys().next().value as string)
    cache.set(key, html)
    return html
  } catch {
    return null
  }
}
