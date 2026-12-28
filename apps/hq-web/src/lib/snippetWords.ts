import { canvasWords } from '~/lib/suiteApi'
import { t } from '~/strings'

const CANVAS_MARKUP = /^\s*(?:\.\.\.|…)?\s*<\/?(canvas|board|model|part|mindmap|node|flow|step|chart|series|stat|row|col|card|text|button|table|tr|timeline|event|sequence|actor|message)\b/

const TAGS_LINE = /^\s*tags:\s*\[([^\]]*)\]\s*$/

/** A note's markdown on one line, without the marks that only make sense laid out: headings, boxes, tables. */
function withoutMarks(snippet: string): string {
  const bare = snippet
    .replace(/```[\w-]*/g, ' ')
    .replace(/\[\[(?:[^\]|]*\|)?([^\]]*)\]\]/g, '$1') // [[note]] and [[note|words]]
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1') // [words](address)
    .replace(/(^|\s)#{1,6}(?=\s)/g, '$1')
    .replace(/(^|\s)[-*+] \[[ xX]\](?=\s)/g, '$1')
    .replace(/\*\*/g, '')
    .replace(/(?:\|\s*:?-{3,}:?\s*)+\|?/g, ' | ') // a table's divider row
  // Two or more bars are a table's cells; one alone may be part of the words.
  const cells = (bare.match(/\|/g)?.length ?? 0) >= 2 ? bare.replace(/\s*\|(?:\s*\|)*\s*/g, ' · ').replace(/^ · | · $/g, '') : bare
  return cells.replace(/\s+/g, ' ').trim()
}

/**
 * A search match reads as words, not as source: `tags: ["coffee", "plan"]` in the header is "Tagged coffee, plan", and
 * a match inside canvas markup is the words on the drawing.
 */
export function snippetWords(snippet: string): string {
  if (CANVAS_MARKUP.test(snippet)) return canvasWords(snippet).split('\n').join(' · ')
  const tags = TAGS_LINE.exec(snippet)?.[1]
    .split(',')
    .map((x) => x.trim().replace(/^["']|["']$/g, ''))
    .filter(Boolean)
  return tags?.length ? t('search_tagged', { tags: tags.join(', ') }) : withoutMarks(snippet)
}
