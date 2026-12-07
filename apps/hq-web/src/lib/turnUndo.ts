// One Undo for a reply: what HQ changed in a turn, taken back in one tap. The reply names the owner's
// message that began the turn (`meta.changed_notes.turn`); the server judges each note on its own
// (docs/provenance/NOTE_MARKS.md, "One Undo for a reply").

import { hqJson } from './hqAuth'

/** What a reply says it changed: how many notes, the first few paths, and the turn Undo is asked about. */
export interface ChangedNotes {
  count: number
  paths: string[]
  turn: string
}

export interface TurnUndoStatus {
  total: number
  undoable: number
}

export interface TurnUndoResult {
  put_back: number
  removed: number
  left: number
}

/** Keeps a well-formed `meta.changed_notes`; anything else is dropped, so a bad row shows no line. */
export function toChangedNotes(raw: unknown): ChangedNotes | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const count = typeof r.count === 'number' && Number.isInteger(r.count) ? r.count : 0
  const turn = typeof r.turn === 'string' ? r.turn.trim() : ''
  if (count < 1 || turn === '') return undefined
  const paths = Array.isArray(r.paths) ? r.paths.filter((p): p is string => typeof p === 'string') : []
  return { count, paths, turn }
}

export const fetchTurnUndo = (turn: string): Promise<TurnUndoStatus> =>
  hqJson(`/api/turn/undo?message_id=${encodeURIComponent(turn)}`)

export const undoTurn = (turn: string): Promise<TurnUndoResult> =>
  hqJson('/api/turn/undo', 'POST', { message_id: turn })

/** Notes put back or sent to the Trash by one press. */
export const undone = (r: TurnUndoResult): number => r.put_back + r.removed

export type UndoLine = 'all' | 'some' | 'none'

/** Which sentence says how it went: everything back, part of it, or nothing left to do. */
export function undoLine(r: TurnUndoResult): UndoLine {
  if (undone(r) === 0) return 'none'
  return r.left === 0 ? 'all' : 'some'
}
