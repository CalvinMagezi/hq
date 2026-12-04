// One live row per piece of work. A session driver posts "Sent to ...", "Left ... working" and "finished a turn" lines;
// each used to take a bubble. Here a run of such lines about the same session (else task) becomes one row.
// Grouping needs no model: it reads `meta.work` (docs/TOPICS_CONTRACT.md section 1), and on rows written before the
// stamp existed it falls back to `meta.driver` and `meta.notice`.

import type { ThreadMessage } from '~/store/threadStore'
import type { WorkKind } from './workStamp'

/** The kinds that fold into a row. A reply, a finished task and anything unknown stay as bubbles: the owner reads those. */
const FOLDS: ReadonlySet<WorkKind> = new Set(['driver_update', 'drive_on', 'coder_result', 'side'])

export interface WorkMember {
  key: string
  kind: WorkKind
  sessionId?: string
}

/** Which row a message belongs to, or null when it stays a bubble. */
export function workOf(m: ThreadMessage): WorkMember | null {
  // Something that asks the owner a question is never folded away.
  if (m.offer || (m.quickReplies?.length ?? 0) > 0 || m.role === 'user') return null
  const w = m.work
  if (w) {
    const key = w.sessionId ?? w.taskId
    return key && FOLDS.has(w.kind) ? { key, kind: w.kind, sessionId: w.sessionId } : null
  }
  if (m.notice?.kind === 'drive_on' && m.notice.subject) return { key: m.notice.subject, kind: 'drive_on', sessionId: m.notice.subject }
  // Before the stamp: a driver post with no tool steps is an update; with steps it was HQ answering a turn.
  if (m.driver && !(m.toolSteps?.length ?? 0)) return { key: m.driver.sessionId, kind: 'driver_update', sessionId: m.driver.sessionId }
  return null
}

export type RowItem =
  | { kind: 'message'; message: ThreadMessage; index: number }
  | { kind: 'work'; id: string; key: string; sessionId?: string; messages: ThreadMessage[] }

/**
 * The chat as a list of bubbles and work rows, oldest first. `index` is the message's place in `messages`.
 * "HQ started driving" is said once per session: a later copy is left out, so old chats that repeated it read clean.
 */
export function buildRows(messages: ThreadMessage[]): RowItem[] {
  const out: RowItem[] = []
  const droveOn = new Set<string>()
  messages.forEach((message, index) => {
    const member = workOf(message)
    if (!member) {
      out.push({ kind: 'message', message, index })
      return
    }
    if (member.kind === 'drive_on') {
      if (droveOn.has(member.key)) return
      droveOn.add(member.key)
    }
    const last = out[out.length - 1]
    if (last?.kind === 'work' && last.key === member.key) last.messages.push(message)
    else out.push({ kind: 'work', id: `work:${message.messageId}`, key: member.key, sessionId: member.sessionId, messages: [message] })
  })
  return out
}

/** Updates a row stands for: the drive-on line is the row's start, not an update. */
export function updateCount(messages: ThreadMessage[]): number {
  return messages.filter((m) => workOf(m)?.kind !== 'drive_on').length || messages.length
}

const MARKDOWN = /[*_`#>]|\[([^\]]*)\]\([^)]*\)/g

/** The latest line of a row as one short plain sentence. */
export function latestLine(messages: ThreadMessage[], max = 90): string {
  const m = messages[messages.length - 1]
  const first = (m?.content ?? '').split('\n').find((l) => l.trim() !== '') ?? ''
  const plain = first.replace(MARKDOWN, (_, label: string | undefined) => label ?? '').replace(/\s+/g, ' ').trim().replace(/\.$/, '')
  return plain.length > max ? `${plain.slice(0, max - 1).trimEnd()}…` : plain
}

export interface WorkInfo {
  name?: string
  running: boolean
}

/** What a row shows of its helper, from the sessions the chat watches. A helper HQ cannot find is not drawn as running. */
export function sessionWorkInfo(sessions: { id: string; label: string; status: string; agent_status: string | null }[], sessionId: string | undefined): WorkInfo {
  const s = sessionId ? sessions.find((x) => x.id === sessionId) : undefined
  if (!s) return { running: false }
  return { name: s.label || undefined, running: s.status === 'running' && s.agent_status !== 'done' }
}
