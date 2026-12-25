import type { FeedRow } from './topicsFeed'

const dayKey = (at: number | string): string => {
  const d = new Date(at)
  return Number.isNaN(d.getTime()) ? '' : `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`
}

/**
 * The list with a day label wherever the day changes between messages, so a time of day always says which day it was.
 * The topics feed already labels some days (above its cards); a label that would only repeat the day above is left out.
 */
export function withDays(rows: FeedRow[]): FeedRow[] {
  const out: FeedRow[] = []
  let day = ''
  for (const row of rows) {
    if (row.kind === 'day') {
      const here = dayKey(row.at)
      if (here && here === day) continue
      day = here || day
    } else if (row.kind === 'message' || row.kind === 'work') {
      const first = row.kind === 'message' ? row.message : row.messages[0]
      const here = first ? dayKey(first.createdAt) : ''
      if (first && here && here !== day) {
        out.push({ kind: 'day', id: `at:${first.messageId}`, at: new Date(first.createdAt).toISOString() })
        day = here
      }
    }
    out.push(row)
  }
  return out
}
