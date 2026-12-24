// What HQ passed to a topic, or offers to, on a reply in the main chat (`meta.topic_cards`, docs/TOPICS_CONTRACT.md section 11).

import { parseRef, type TopicRef } from './topicRef'

export interface TopicCard {
  /** HQ asks first; otherwise it already sent the words. */
  offer: boolean
  /** Absent on an offer to start a topic that does not exist yet. */
  topic?: TopicRef
  name: string
  /** What was sent, or exactly what a tap would send. */
  prompt: string
  answer?: 'taken' | 'declined'
}

const text = (v: unknown): string => (typeof v === 'string' ? v.trim() : '')

function toCard(raw: unknown): TopicCard | null {
  if (!raw || typeof raw !== 'object') return null
  const r = raw as Record<string, unknown>
  const name = text(r.name)
  if (!name || (r.kind !== 'offer' && r.kind !== 'sent')) return null
  return {
    offer: r.kind === 'offer',
    topic: parseRef(r.topic) ?? undefined,
    name,
    prompt: text(r.prompt),
    answer: r.answer === 'taken' || r.answer === 'declined' ? r.answer : undefined,
  }
}

/** Every entry keeps its place, an unknown one as null: an answer names a card by its place in HQ's own list. */
export function toTopicCards(raw: unknown): (TopicCard | null)[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const cards = raw.map(toCard)
  return cards.some((c) => c !== null) ? cards : undefined
}

/** The topic a line in the main chat reports on (`meta.topic_rollup`), so the line can lead there. */
export function toReportsOn(raw: unknown): TopicRef | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  return parseRef({ id: r.topic_id, tag: r.tag, name: r.name }) ?? undefined
}
