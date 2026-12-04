// What a chat message says about the piece of work that wrote it: `meta.work` (docs/TOPICS_CONTRACT.md section 1) and
// `meta.notice`. Both are read defensively: a field that is not what the contract says is dropped, never an error.

/** The kinds the server sends. A kind this app does not know reads as `other`. */
export type WorkKind = 'driver_update' | 'driver_reply' | 'drive_on' | 'task_done' | 'coder_result' | 'side' | 'other'

const KINDS: readonly WorkKind[] = ['driver_update', 'driver_reply', 'drive_on', 'task_done', 'coder_result', 'side']

export interface WorkStamp {
  sessionId?: string
  taskId?: string
  initiativeId?: string
  kind: WorkKind
}

/** An owner-facing line (`meta.notice`): it never reaches the model, and carries no footers. */
export interface NoticeMeta {
  kind: string
  subject?: string
  displayId?: string
}

const text = (v: unknown): string | undefined => (typeof v === 'string' && v.trim() !== '' ? v : undefined)

/** The stamp of `meta.work`, or undefined when it names no session, task or initiative. */
export function toWorkStamp(raw: unknown): WorkStamp | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const sessionId = text(r.session_id)
  const taskId = text(r.task_id)
  const initiativeId = text(r.initiative_id)
  if (!sessionId && !taskId && !initiativeId) return undefined
  const kind = KINDS.find((k) => k === r.kind) ?? 'other'
  return { sessionId, taskId, initiativeId, kind }
}

export function toNotice(raw: unknown): NoticeMeta | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const kind = text(r.kind)
  if (!kind) return undefined
  return { kind, subject: text(r.subject), displayId: text(r.display_id) }
}
