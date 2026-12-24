import { plainText } from './replyText'

// HQ writes a topic's summary for itself: markdown, with refs back to messages ("m:1a2b3c4d") that mean nothing to a person.

const REF = 'm:[0-9a-f]{4,}'
/** Refs in their brackets, or bare, with the space before them. */
const REFS = new RegExp(`\\s*[([]\\s*(?:ref:?\\s*)?${REF}(?:\\s*[,;]\\s*${REF})*\\s*[)\\]]|\\s*\\b${REF}\\b`, 'gi')

/** The summary as a person reads it: the same markdown without the message refs. Code keeps its text. */
export function standsMarkdown(summary: string): string {
  return summary
    .split(/(```[\s\S]*?(?:```|$)|`[^`\n]*`)/)
    .map((part, i) => (i % 2 ? part : part.replace(REFS, '')))
    .join('')
    .trim()
}

/** The one line on a folded topic's card, in plain words. */
export function standsLine(line: string | null | undefined): string {
  return plainText(line ? standsMarkdown(line) : '')
}
