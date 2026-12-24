import type { TaskItem } from '~/lib/tasksApi'
import { parseEstimate } from './taskFields'

/** The words in a task's edit form. */
export interface TaskDraft {
  title: string
  description: string
  tags: string
  assignees: string
  due: string
  start: string
  estimate: string
  reason: string
  waiting: string
  long: boolean
}

export function draftOf(task: TaskItem): TaskDraft {
  return {
    title: task.title,
    description: task.description,
    tags: task.tags.join(', '),
    assignees: task.assignees.join(', '),
    due: task.due_date ?? '',
    start: task.start_date ?? '',
    estimate: task.estimate_minutes === null ? '' : String(task.estimate_minutes),
    reason: task.blocked_reason ?? '',
    waiting: task.waiting_on ?? '',
    long: task.long_horizon,
  }
}

const words = (list: string) =>
  list
    .split(',')
    .map((w) => w.trim())
    .filter(Boolean)

/**
 * What the form changed since it opened, and nothing else: a helper may have rewritten another field meanwhile, and
 * sending the old value back would undo that.
 */
export function draftPatch(opened: TaskDraft, now: TaskDraft, blocked: boolean): Record<string, unknown> {
  const patch: Record<string, unknown> = {}
  if (now.title !== opened.title) patch.title = now.title
  if (now.description !== opened.description) patch.description = now.description
  if (now.tags !== opened.tags) patch.tags = words(now.tags)
  if (now.assignees !== opened.assignees) patch.assignees = words(now.assignees)
  if (now.due !== opened.due) patch.due_date = now.due || null
  if (now.start !== opened.start) patch.start_date = now.start || null
  if (now.estimate !== opened.estimate) patch.estimate_minutes = parseEstimate(now.estimate)
  if (now.long !== opened.long) patch.long_horizon = now.long
  if (blocked && now.reason !== opened.reason) patch.blocked_reason = now.reason.trim() || null
  if (blocked && now.waiting !== opened.waiting) patch.waiting_on = now.waiting.trim() || null
  return patch
}
