// A topic named inside another object (docs/TOPICS_CONTRACT.md section 3). Kept apart so a chat message can carry one
// without the chat reading code needing the whole topics client.

export interface TopicRef {
  id: string
  /** Without the hash. Unique, and still works after a rename or merge. */
  tag: string
  name: string
}

const obj = (v: unknown): Record<string, unknown> | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null)
const str = (v: unknown): string | undefined => (typeof v === 'string' && v !== '' ? v : undefined)

/** A reference from the wire, or null when it lacks an id or a tag. */
export function parseRef(raw: unknown): TopicRef | null {
  const r = obj(raw)
  const id = str(r?.id)
  const tag = str(r?.tag)
  if (!r || !id || !tag) return null
  return { id, tag, name: str(r.name) ?? tag }
}

/** The `topics` of a note or folder answer (docs/TOPICS_CONTRACT.md section 10): at most five refs, absent from an old server or with Topics off. */
export function parseNoteTopics(raw: unknown): TopicRef[] {
  return Array.isArray(raw) ? raw.flatMap((x) => parseRef(x) ?? []) : []
}
