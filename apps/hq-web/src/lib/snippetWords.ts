import { canvasWords } from '~/lib/suiteApi'
import { t } from '~/strings'

const CANVAS_MARKUP = /^\s*(?:\.\.\.|…)?\s*<\/?(canvas|board|model|part|mindmap|node|flow|step|chart|series|stat|row|col|card|text|button|table|tr|timeline|event|sequence|actor|message)\b/

const TAGS_LINE = /^\s*tags:\s*\[([^\]]*)\]\s*$/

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
  return tags?.length ? t('search_tagged', { tags: tags.join(', ') }) : snippet
}
