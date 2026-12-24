import type { Initiative, TaskItem } from '~/lib/tasksApi'
import { parseSqliteUtc } from '~/lib/tasksApi'

export interface TaskRow {
  task: TaskItem
  depth: 0 | 1
  /** Set when a sub-task is shown without its parent (the parent was filtered out). */
  parentLabel?: string
}

export function parentLabelFor(task: TaskItem, byId: Map<string, TaskItem>): string | undefined {
  if (!task.parent_task_id) return undefined
  const parent = byId.get(task.parent_task_id)
  return parent ? `${parent.display_id} ${parent.title}` : undefined
}

function readTime(raw: string | null | undefined): number {
  const at = raw ? parseSqliteUtc(raw).getTime() : 0
  return Number.isNaN(at) ? 0 : at
}

interface TaskTimes {
  activity: number
  created: number
}

/** Each task's times, read once: a sort of 900 tasks asked for them 18,000 times. Tasks are replaced, never changed in place. */
const timesOf = new WeakMap<TaskItem, TaskTimes>()

function times(task: TaskItem): TaskTimes {
  let known = timesOf.get(task)
  if (!known) {
    known = { activity: readTime(task.updated_at || task.created_at), created: readTime(task.created_at) }
    timesOf.set(task, known)
  }
  return known
}

const taskActivityTime = (task: TaskItem): number => times(task).activity
const taskCreatedTime = (task: TaskItem): number => times(task).created

/**
 * Compares tasks by latest activity descending (updated_at, then created_at),
 * with deterministic tie-breaking on display_id then id.
 */
export function compareTasksByActivity(a: TaskItem, b: TaskItem): number {
  const aAct = taskActivityTime(a)
  const bAct = taskActivityTime(b)
  if (bAct !== aAct) {
    return bAct - aAct
  }
  const aCreated = taskCreatedTime(a)
  const bCreated = taskCreatedTime(b)
  if (bCreated !== aCreated) {
    return bCreated - aCreated
  }
  const idCompare = (b.display_id || '').localeCompare(a.display_id || '')
  if (idCompare !== 0) return idCompare
  return (b.id || '').localeCompare(a.id || '')
}

/** The list section a task sits in: its initiative's name. */
export function sectionName(task: TaskItem, initiativeById: Map<string, Initiative>): string {
  return initiativeById.get(task.initiative_id)?.name ?? 'Other'
}

/** The tasks that are not inside a collapsed section: the ones actually on screen. */
export function withoutSections(
  tasks: TaskItem[],
  collapsed: ReadonlySet<string>,
  initiativeById: Map<string, Initiative>
): TaskItem[] {
  if (collapsed.size === 0) return tasks
  return tasks.filter((t) => !collapsed.has(sectionName(t, initiativeById)))
}

/**
 * Groups tasks by initiative name. Initiative groups are sorted by the latest
 * activity of their tasks (newest task group first), with deterministic tie-break
 * on initiative name. Tasks within each group are ordered by activity descending.
 */
export function groupByInitiative(
  tasks: TaskItem[],
  initiativeById: Map<string, Initiative>
): [string, TaskItem[]][] {
  const groups = new Map<string, TaskItem[]>()
  for (const t of tasks) {
    const name = sectionName(t, initiativeById)
    const list = groups.get(name) ?? []
    list.push(t)
    groups.set(name, list)
  }

  // Sort tasks within each initiative group by activity descending
  for (const list of groups.values()) {
    list.sort(compareTasksByActivity)
  }

  return Array.from(groups.entries()).sort((a, b) => {
    const aNewest = a[1].length > 0 ? taskActivityTime(a[1][0]) : 0
    const bNewest = b[1].length > 0 ? taskActivityTime(b[1][0]) : 0
    if (bNewest !== aNewest) {
      return bNewest - aNewest
    }
    return a[0].localeCompare(b[0])
  })
}

/**
 * Orders `tasks` so each sub-task follows its parent. A sub-task whose parent
 * is not in `tasks` stays at the top level and carries its parent's label.
 * Sibling subtasks are ordered by activity descending.
 */
export function nestRows(tasks: TaskItem[], allById: Map<string, TaskItem>, collapsed?: Set<string>): TaskRow[] {
  const visible = new Set(tasks.map((t) => t.id))
  const children = new Map<string, TaskItem[]>()
  for (const t of tasks) {
    if (!t.parent_task_id || !visible.has(t.parent_task_id)) continue
    const list = children.get(t.parent_task_id) ?? []
    list.push(t)
    children.set(t.parent_task_id, list)
  }

  const rows: TaskRow[] = []
  for (const task of tasks) {
    if (task.parent_task_id && visible.has(task.parent_task_id)) continue
    rows.push({ task, depth: 0, parentLabel: parentLabelFor(task, allById) })
    if (collapsed?.has(task.id)) continue
    const kids = (children.get(task.id) ?? []).sort(compareTasksByActivity)
    for (const child of kids) rows.push({ task: child, depth: 1 })
  }
  return rows
}
