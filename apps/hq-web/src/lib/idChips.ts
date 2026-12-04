// Long session and task ids make prose hard to read. They become short chips; the whole id is behind a tap.

const SESSION = /\bhs-([a-z0-9-]*?)-?([0-9a-f]{6,12})\b/
const UUID = /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/
const PREFIXED = /\b(?:ses|tsk|ini)_[a-z0-9]{4,}\b/
const ANY_ID = new RegExp(`${SESSION.source}|${UUID.source}|${PREFIXED.source}`, 'g')

export interface IdParts {
  /** What the chip says: the helper's tool and the last four characters, or just the tail. */
  short: string
  full: string
}

export function shortId(id: string): IdParts {
  const tail = id.replace(/[^a-z0-9]/gi, '').slice(-4)
  const s = SESSION.exec(id)
  const name = s && s[1] ? s[1].replace(/-+$/, '') : id.startsWith('hs-') ? 'helper' : ''
  return { short: name ? `${name} …${tail}` : `…${tail}`, full: id }
}

export type TextPart = { text: string } | { id: IdParts }

/** Plain text cut into words and ids. */
export function splitIds(text: string): TextPart[] {
  const out: TextPart[] = []
  let at = 0
  for (const m of text.matchAll(ANY_ID)) {
    const i = m.index ?? 0
    if (i > at) out.push({ text: text.slice(at, i) })
    out.push({ id: shortId(m[0]) })
    at = i + m[0].length
  }
  if (at < text.length) out.push({ text: text.slice(at) })
  return out
}

const SKIP = new Set(['code', 'pre', 'a', 'button', 'script', 'style'])
const escapeAttr = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;')

/**
 * Sanitized reply HTML with its ids turned into chips (`<button data-id-chip>`). Text inside code, links and buttons
 * is left alone: a path or command that holds an id must still copy exactly. Returns the input when it holds no id.
 */
export function chipIdsInHtml(html: string, label: (full: string) => string): string {
  if (!new RegExp(ANY_ID.source).test(html)) return html
  const parts = html.split(/(<[^>]*>)/g)
  const stack: string[] = []
  return parts
    .map((part) => {
      if (part.startsWith('<')) {
        const tag = /^<\s*(\/?)\s*([a-z0-9]+)/i.exec(part)
        if (tag && !part.endsWith('/>')) {
          const name = tag[2].toLowerCase()
          if (SKIP.has(name)) {
            if (tag[1]) stack.pop()
            else stack.push(name)
          }
        }
        return part
      }
      if (stack.length > 0 || part === '') return part
      return part.replace(ANY_ID, (id) => {
        const { short } = shortId(id)
        return `<button type="button" class="hq-id-chip" data-id-chip="${escapeAttr(id)}" aria-label="${escapeAttr(label(id))}">${short}</button>`
      })
    })
    .join('')
}
