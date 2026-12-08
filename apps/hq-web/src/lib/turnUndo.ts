// One Undo for a reply: what HQ changed in a turn, taken back in one tap. The reply names the owner's
// message that began the turn (`meta.changed_notes.turn`); the server judges each note on its own
// (docs/provenance/NOTE_MARKS.md, "One Undo for a reply").

import { hqJson } from './hqAuth'

/** What a reply says it changed: how many notes, the first few paths, and the turn Undo is asked about. */
export interface ChangedNotes {
  count: number
  paths: string[]
  turn: string
  /** Topic moves and Needs-you clears besides the notes. With any, the line speaks of changes, not notes. */
  items: number
}

export interface TurnUndoStatus {
  total: number
  undoable: number
}

export interface TurnUndoResult {
  put_back: number
  removed: number
  topics: number
  restored: number
  left: number
}

/** Keeps a well-formed `meta.changed_notes`; anything else is dropped, so a bad row shows no line. */
export function toChangedNotes(raw: unknown): ChangedNotes | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const whole = (v: unknown) => (typeof v === 'number' && Number.isInteger(v) && v > 0 ? v : 0)
  const count = whole(r.count)
  const items = whole(r.items)
  const turn = typeof r.turn === 'string' ? r.turn.trim() : ''
  if (count + items < 1 || turn === '') return undefined
  const paths = Array.isArray(r.paths) ? r.paths.filter((p): p is string => typeof p === 'string') : []
  return { count, paths, turn, items }
}

export const fetchTurnUndo = (turn: string): Promise<TurnUndoStatus> =>
  hqJson(`/api/turn/undo?message_id=${encodeURIComponent(turn)}`)

export const undoTurn = (turn: string): Promise<TurnUndoResult> =>
  hqJson('/api/turn/undo', 'POST', { message_id: turn })

/** Everything one press took back: notes, topic moves and cleared items. */
export const undone = (r: TurnUndoResult): number => r.put_back + r.removed + (r.topics ?? 0) + (r.restored ?? 0)

export type UndoLine = 'all' | 'some' | 'none'

/** Which sentence says how it went: everything back, part of it, or nothing left to do. */
export function undoLine(r: TurnUndoResult): UndoLine {
  if (undone(r) === 0) return 'none'
  return r.left === 0 ? 'all' : 'some'
}
