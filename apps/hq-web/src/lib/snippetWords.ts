import { t } from '~/strings'

const TAGS_LINE = /^\s*tags:\s*\[([^\]]*)\]\s*$/

/** A search match in the note's own header reads as words: `tags: ["coffee", "plan"]` is "Tagged coffee, plan". */
export function snippetWords(snippet: string): string {
  const tags = TAGS_LINE.exec(snippet)?.[1]
    .split(',')
    .map((x) => x.trim().replace(/^["']|["']$/g, ''))
    .filter(Boolean)
  return tags?.length ? t('search_tagged', { tags: tags.join(', ') }) : snippet
}
