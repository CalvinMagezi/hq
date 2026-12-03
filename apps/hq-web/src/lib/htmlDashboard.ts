import { splitFrontmatter } from './hqmd'

const HTML_EXT = /\.html?$/i
const HTML_DOC_START = /^(?:<!doctype\s+html\b|<html\b)/i

/** Whether a vault path points at an HTML document. */
export function isHtmlPath(path: string | null | undefined): boolean {
  return typeof path === 'string' && HTML_EXT.test(path.trim())
}

/**
 * Returns the standalone HTML document when a note or file is an HTML dashboard,
 * or null when it should render as normal markdown or a suite note.
 */
export function extractHtmlDocument(content: string, path?: string | null): string | null {
  if (!content) return null
  const { body } = splitFrontmatter(content)
  const trimmed = body.trim()
  if (!trimmed) return null
  if (isHtmlPath(path)) return trimmed
  if (HTML_DOC_START.test(trimmed)) return trimmed
  return extractFencedHtmlDocument(trimmed)
}

/** Most prose a note may carry around its one HTML block and still count as a dashboard. */
const FENCED_MAX_OUTSIDE = 500
/** Shortest HTML block worth drawing as a page; below it the note is a code example. */
const FENCED_MIN_HTML = 60
const FENCE_OPEN = /^ {0,3}(`{3,}|~{3,})[ \t]*([A-Za-z0-9_-]*)[^\n]*$/

/**
 * An agent often saves a dashboard as a heading and one fenced ```html block. That is a page,
 * not a note with code in it. Returns the HTML inside the fence when it is a whole document and
 * is the substance of the note: one fence only, at most a short heading or caption around it, and
 * the HTML at least twice as long as everything else. A guide that quotes a snippet fails these.
 */
function extractFencedHtmlDocument(body: string): string | null {
  const lines = body.split(/\r?\n/)
  const outside: string[] = []
  let inner: string[] | null = null
  let closer: RegExp | null = null
  let open = false
  for (const line of lines) {
    if (open && closer) {
      if (closer.test(line)) {
        open = false
        closer = null
      } else {
        inner?.push(line)
      }
      continue
    }
    const m = FENCE_OPEN.exec(line)
    if (!m) {
      outside.push(line)
      continue
    }
    if (inner) return null // a second fence of any kind: this is a document with code in it
    if (!/^html?$/i.test(m[2] ?? '')) return null
    const fence = m[1]
    inner = []
    open = true
    closer = new RegExp(`^ {0,3}${fence[0] === '`' ? '`' : '~'}{${fence.length},}[ \\t]*$`)
  }
  if (!inner || open) return null // no HTML fence, or one that never closes
  const html = inner.join('\n').trim()
  const rest = outside.join('\n').trim()
  if (html.length < FENCED_MIN_HTML || !HTML_DOC_START.test(html)) return null
  if (rest.length > FENCED_MAX_OUTSIDE || html.length < rest.length * 2) return null
  return html
}

/**
 * What the frame may load: its own inline markup, style, script, and `data:` or `blob:` pictures
 * and fonts. No network, no outside images or fonts, no forms, no `<base>`. This is put at the top
 * of the frame's document so the page keeps the no-outside-network rule even where the app's own
 * policy is not what the frame inherits. The web server's policy still applies on top of it.
 */
export const HTML_FRAME_POLICY =
  "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'"

const FRAME_META = `<meta http-equiv="Content-Security-Policy" content="${HTML_FRAME_POLICY}">`

/**
 * The document the frame shows: the dashboard with the no-network policy put ahead of any of its
 * own markup. The policy goes after `<!doctype>` (so the page keeps standards mode) and after
 * `<head>` or `<html>` when present; the saved file is the original, never this copy.
 */
export function frameDocument(html: string): string {
  const after = (re: RegExp): string | null => {
    const m = re.exec(html)
    return m ? html.slice(0, m.index + m[0].length) + FRAME_META + html.slice(m.index + m[0].length) : null
  }
  return (
    after(/<head(?:\s[^>]*)?>/i) ??
    after(/<html(?:\s[^>]*)?>/i) ??
    after(/^\s*<!doctype[^>]*>/i) ??
    FRAME_META + html
  )
}

/** File name used when saving an HTML dashboard to disk. */
export function htmlSaveFileName(path?: string | null): string {
  const base = path?.split('/').filter(Boolean).pop()?.trim()
  if (!base) return 'dashboard.html'
  if (HTML_EXT.test(base)) return base
  if (/\.md$/i.test(base)) return base.replace(/\.md$/i, '.html')
  return `${base}.html`
}
