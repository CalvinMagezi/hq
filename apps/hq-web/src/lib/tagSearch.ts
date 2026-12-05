// `#tag` in a Vault search (V-Phone-Tag): the topic, its notes and its messages, grouped. The topic and its notes come from
// the topics routes, the messages from the chat search, which already reads `#tag`; nothing here asks the server for more.

import { searchNotes } from './vaultApi'
import { searchThreads, type MessageHit } from './threadSearchApi'
import { topicsApi, type Topic, type TopicNote } from './topicsApi'

export interface TagQuery {
  /** Lower case, without the hash. */
  tag: string
  /** What follows the tag: words the notes and messages must also match. Empty for the whole topic. */
  words: string
}

const TAG_FIRST = /^\s*#([a-z0-9][a-z0-9-]*)(?:\s+(.*))?$/i

/** A query that starts with `#tag` is a topic search; anything else is the ordinary one. */
export function parseTagQuery(query: string): TagQuery | null {
  const m = TAG_FIRST.exec(query)
  return m ? { tag: m[1].toLowerCase(), words: (m[2] ?? '').trim() } : null
}

/** The most notes of a topic one search reads; the topic page pages the rest. */
export const TAG_NOTES_CAP = 200
/** The most messages one search names. */
export const TAG_MESSAGES_CAP = 20

export interface TagResult {
  /** The topic whose tag was typed, or none (a partly typed tag, or no such topic). */
  topic: Topic | null
  /** Topics whose tag or name starts with what was typed, when none matches exactly. */
  candidates: Topic[]
  notes: TopicNote[]
  /** All the notes of the topic, matched or not: the card says "14 notes". */
  noteTotal: number
  /** The notes index has not finished its first pass. */
  partial: boolean
  messages: MessageHit[]
  /** The message search did not answer: the notes still show. */
  messagesFailed: boolean
}

const norm = (s: string) => s.toLowerCase()

/** Notes whose title or path holds every word, or that the Vault's own search found for those words. */
export function matchNotes(notes: TopicNote[], words: string, found: ReadonlySet<string>): TopicNote[] {
  const parts = norm(words).split(/\s+/).filter(Boolean)
  if (parts.length === 0) return notes
  return notes.filter((n) => found.has(n.path) || parts.every((w) => norm(`${n.title} ${n.path}`).includes(w)))
}

export async function searchByTag({ tag, words }: TagQuery): Promise<TagResult> {
  const listed = await topicsApi.list({ state: 'all', q: tag, limit: 8 })
  const topic = listed.find((x) => x.tag.toLowerCase() === tag) ?? null
  if (!topic) return { topic: null, candidates: listed.filter((x) => x.tag.toLowerCase().startsWith(tag)).slice(0, 5), notes: [], noteTotal: 0, partial: false, messages: [], messagesFailed: false }
  const [page, found, said] = await Promise.all([
    topicsApi.notes(topic.id, { limit: TAG_NOTES_CAP }),
    words ? searchNotes(words).then((r) => new Set(r.results.map((h) => h.notePath))).catch(() => new Set<string>()) : Promise.resolve(new Set<string>()),
    searchThreads(`#${topic.tag}${words ? ` ${words}` : ''}`).then((r) => r.messages.filter((m) => m.topic?.id === topic.id).slice(0, TAG_MESSAGES_CAP)).catch(() => null),
  ])
  return { topic, candidates: [], notes: matchNotes(page.items, words, found), noteTotal: page.total, partial: page.partial, messages: said ?? [], messagesFailed: said === null }
}
