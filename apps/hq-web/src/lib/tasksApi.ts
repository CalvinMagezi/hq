import { hqFetch, readJson } from './hqAuth'
import { t } from '~/strings'

export type TaskStatus = 'to_do' | 'in_progress' | 'blocked' | 'ready_for_review' | 'complete'
export type TaskPriority = 'urgent' | 'high' | 'normal' | 'low'

export interface Space {
  id: string
  name: string
  slug: string
  created_at?: string
}

export interface Folder {
  id: string
  space_id: string
  name: string
  slug: string
}

export interface Initiative {
  id: string
  space_id: string
  folder_id: string | null
  name: string
  slug: string
  id_prefix: string
  /** UTC time the list was archived (hidden from the lists); null while shown. */
  shelved_at: string | null
}

export interface TaskItem {
  id: string
  display_id: string
  initiative_id: string
  title: string
  description: string
  status: TaskStatus
  priority: TaskPriority | null
  due_date: string | null
  start_date: string | null
  /** UTC 'YYYY-MM-DD HH:MM:SS' of the first move into in_progress; null = unknown. */
  work_started_at: string | null
  /** UTC timestamp of the first move into ready_for_review; null = unknown. */
  first_ready_for_review_at: string | null
  /** UTC timestamp of the latest move into complete; null = not complete or not recorded. */
  completed_at: string | null
  /** Planned effort in minutes; null = no estimate. */
  estimate_minutes: number | null
  /** Why a blocked task is stuck, and what it waits on. Both clear when it leaves blocked. */
  blocked_reason: string | null
  waiting_on: string | null
  blocked_since: string | null
  /** Work over many turns: a session finishing a turn or exiting does not move the task. */
  long_horizon: boolean
  /** UTC time it was deleted (restorable); null for a task that is not. */
  archived_at: string | null
  /** UTC time it was archived (hidden from the lists, still live for agents); null while shown. */
  shelved_at: string | null
  /** Set on sub-tasks; nesting is one level deep. */
  parent_task_id: string | null
  tags: string[]
  /** Who the task is for: agents or people. Tags say what it is about. */
  assignees: string[]
  /** Internal ids of the tasks this one waits for. */
  depends_on: string[]
  /** Display ids of dependencies that are not complete yet. */
  blocked_by: string[]
  subtask_count: number
  subtask_done: number
  created_by: string
  created_at: string
  updated_at: string
}

/** Update responses carry soft-dependency warnings alongside the task. */
export type TaskUpdateResult = TaskItem & { warnings?: string[] }

export interface TaskComment {
  id: number
  author: string
  body: string
  created_at: string
}

interface ListTasksFilter {
  space_id?: string
  initiative_id?: string
  status?: TaskStatus
  tag?: string
  priority?: TaskPriority
  /** List deleted tasks instead of the rest. */
  archived?: boolean
  /** Whether archived tasks are listed: the server's default is `include`. */
  shelf?: 'include' | 'exclude' | 'only'
}

export const HTTP_CONFLICT = 409

/** Rows per request. The server caps a page at 500, so a longer list takes several. */
export const TASK_PAGE_SIZE = 500

interface TaskPage {
  tasks: TaskItem[]
  total: number
  has_more: boolean
}

/** Follows `has_more` so a list longer than one page is never cut. An empty page ends the loop. */
export async function collectTaskPages(
  fetchPage: (offset: number) => Promise<TaskPage>
): Promise<{ count: number; total: number; tasks: TaskItem[] }> {
  // A task edited between two requests moves to the front of the list and shifts
  // the later pages by one, so a row can arrive twice: the id keeps it once.
  const byId = new Map<string, TaskItem>()
  let total = 0
  let read = 0
  for (;;) {
    const page = await fetchPage(read)
    read += page.tasks.length
    for (const task of page.tasks) byId.set(task.id, task)
    total = page.total
    if (!page.has_more || page.tasks.length === 0) break
  }
  return { count: byId.size, total, tasks: [...byId.values()] }
}

export async function fetchTasksClient(
  filter?: ListTasksFilter
): Promise<{ count: number; total: number; tasks: TaskItem[] }> {
  const qs = new URLSearchParams()
  if (filter?.space_id) qs.set('space_id', filter.space_id)
  if (filter?.initiative_id) qs.set('initiative_id', filter.initiative_id)
  if (filter?.status) qs.set('status', filter.status)
  if (filter?.tag) qs.set('tag', filter.tag)
  if (filter?.priority) qs.set('priority', filter.priority)
  if (filter?.archived) qs.set('archived', 'true')
  if (filter?.shelf) qs.set('shelf', filter.shelf)
  qs.set('limit', String(TASK_PAGE_SIZE))
  return collectTaskPages(async (offset) => {
    qs.set('offset', String(offset))
    return readJson(await hqFetch(`/api/tasks?${qs.toString()}`))
  })
}

export interface TaskCounts {
  open: number
  /** Ready to check or stuck: waiting on the person. */
  waiting: number
}

/** How many tasks are open and how many wait on the person, from the list's totals and not its rows. */
export async function fetchTaskCounts(): Promise<TaskCounts> {
  const total = async (status?: TaskStatus) => {
    const page: TaskPage = await readJson(await hqFetch(`/api/tasks?shelf=exclude&limit=1${status ? `&status=${status}` : ''}`))
    return page.total
  }
  const [all, complete, ready, blocked] = await Promise.all([total(), total('complete'), total('ready_for_review'), total('blocked')])
  return { open: all - complete, waiting: ready + blocked }
}

export async function fetchSpacesClient(): Promise<{ spaces: Space[] }> {
  return readJson(await hqFetch('/api/spaces'))
}

export async function createSpaceClient(name: string): Promise<Space> {
  return readJson(
    await hqFetch('/api/spaces', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name }),
    })
  )
}

export async function fetchInitiativesClient(spaceId?: string): Promise<{ initiatives: Initiative[] }> {
  const qs = spaceId ? `?space_id=${encodeURIComponent(spaceId)}` : ''
  return readJson(await hqFetch(`/api/initiatives${qs}`))
}

export async function fetchFoldersClient(spaceId?: string): Promise<{ folders: Folder[] }> {
  const qs = spaceId ? `?space_id=${encodeURIComponent(spaceId)}` : ''
  return readJson(await hqFetch(`/api/folders${qs}`))
}

export async function createInitiativeClient(spaceId: string, name: string, folder?: string): Promise<Initiative> {
  return readJson(
    await hqFetch('/api/initiatives', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ space_id: spaceId, name, folder }),
    })
  )
}

export interface CreateTaskInput {
  /** HQ drops a repeat of this id, so a create whose answer was lost is never made twice. */
  client_id?: string
  title: string
  description?: string
  initiative_id?: string
  space_id?: string
  folder?: string
  initiative?: string
  priority?: TaskPriority
  due_date?: string
  start_date?: string
  parent_task_id?: string
  depends_on?: string[]
  tags?: string[]
  created_by?: string
  estimate_minutes?: number
  long_horizon?: boolean
  assignees?: string[]
}

export async function createTaskClient(input: CreateTaskInput): Promise<TaskItem> {
  return readJson(
    await hqFetch('/api/tasks', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export interface UpdateTaskInput {
  title?: string
  description?: string
  status?: TaskStatus
  priority?: TaskPriority | null
  due_date?: string | null
  start_date?: string | null
  parent_task_id?: string | null
  add_depends_on?: string[]
  remove_depends_on?: string[]
  tags?: string[]
  estimate_minutes?: number | null
  blocked_reason?: string | null
  waiting_on?: string | null
  long_horizon?: boolean
  assignees?: string[]
  expected_status?: TaskStatus
}

export async function updateTaskClient(id: string, input: UpdateTaskInput): Promise<TaskUpdateResult> {
  return readJson(
    await hqFetch(`/api/tasks/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
  )
}

export async function deleteTaskClient(
  id: string,
  cascade = false,
  purge = false
): Promise<{ deleted: boolean; id: string; deleted_ids: string[] }> {
  const flags = [cascade && 'cascade=true', purge && 'purge=true'].filter(Boolean)
  const qs = flags.length ? `?${flags.join('&')}` : ''
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(id)}${qs}`, { method: 'DELETE' }))
}

export async function fetchCommentsClient(taskId: string): Promise<{ comments: TaskComment[] }> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/comments`))
}

export async function addCommentClient(taskId: string, body: string, author = 'operator'): Promise<TaskComment> {
  return readJson(
    await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/comments`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ body, author }),
    })
  )
}

export const STATUS_LABELS: Record<TaskStatus, string> = {
  to_do: t('board_col_todo'),
  in_progress: t('board_col_working'),
  blocked: t('board_col_stuck'),
  ready_for_review: t('board_col_ready'),
  complete: t('board_col_done'),
}

export const STATUS_ORDER: TaskStatus[] = ['to_do', 'in_progress', 'blocked', 'ready_for_review', 'complete']

/**
 * Rust's `datetime('now')` (used for created_at/updated_at across hq-db,
 * this table included) writes naive UTC as "YYYY-MM-DD HH:MM:SS" with no
 * timezone marker. `new Date(...)` on that string parses it as local time
 * in most browsers, silently shifting every timestamp by the viewer's UTC
 * offset. Normalize to a real UTC ISO string before handing it to Date.
 */
export function parseSqliteUtc(s: string): Date {
  const iso = s.includes('T') ? s : s.replace(' ', 'T')
  // RFC 3339 from HQ carries its own Z or offset; only the old zoneless SQLite text is taken as UTC.
  return new Date(/(?:Z|[+-]\d\d:?\d\d)$/i.test(iso) ? iso : `${iso}Z`)
}

/** One agent session holding a task for a stretch of time. Times are UTC like every other timestamp. */
export interface WorkSession {
  id: string
  task_id: string
  actor: string
  harness: string
  host: string
  cwd: string
  branch: string
  harness_session_id: string | null
  started_at: string
  last_heartbeat_at: string
  ended_at: string | null
  end_reason: string | null
  /** Seconds from start to the end, or to the last sign of life while live. */
  active_seconds: number
}

export interface TimeSummary {
  estimate_minutes: number | null
  leased_seconds: number
  lease_count: number
  /** What agents said they spent on work no lease measured; not part of leased_seconds. */
  reported_seconds: number
  live: boolean
  time_to_start_seconds: number | null
  cycle_seconds: number | null
  /** null when the task predates the full event log. */
  status_seconds: Record<string, number> | null
  /** Leased minutes minus the estimate; positive means over. */
  variance_minutes: number | null
  subtasks: { count: number; leased_seconds: number; estimate_minutes: number; with_estimate: number } | null
}

export async function fetchTaskTimeClient(taskId: string): Promise<TimeSummary> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/time`))
}

export async function fetchTaskWorkSessionsClient(taskId: string): Promise<{ work_sessions: WorkSession[] }> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/work-sessions`))
}

/** Recent work across all tasks, for drawing actual work beside the plan on the timeline. */
export async function fetchRecentWorkSessionsClient(days: number): Promise<{ work_sessions: WorkSession[] }> {
  return readJson(await hqFetch(`/api/work-sessions?days=${days}`))
}

export type LinkKind = 'vault_note' | 'chat_thread' | 'session' | 'commit' | 'pr' | 'url' | 'task' | 'email' | 'event' | 'doc'

/** A typed link from a task to what it came from or produced. */
export interface TaskLinkItem {
  id: number
  task_id: string
  kind: LinkKind
  ref: string
  label: string
  direction: 'origin' | 'related' | 'produced'
  created_by: string
  created_at: string
  /** For a `task` link, the task it points at. */
  linked_task?: { id: string; display_id: string; title: string; status: TaskStatus }
}

export async function fetchTaskLinksClient(taskId: string): Promise<{ links: TaskLinkItem[] }> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/links`))
}

/** The tasks that link to a thing, for example every task started from a vault note. */
export async function fetchTasksLinkedToClient(kind: LinkKind, ref: string): Promise<{ count: number; tasks: TaskItem[] }> {
  return readJson(await hqFetch(`/api/tasks/linked?kind=${encodeURIComponent(kind)}&ref=${encodeURIComponent(ref)}`))
}

/** Brings an archived task, and the sub-tasks archived with it, back. */
export async function restoreTaskClient(id: string): Promise<TaskItem> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(id)}/restore`, { method: 'POST' }))
}

/** Takes a task back from whoever holds it. The owner's call: agents have no way to do this. */
export async function freeTaskClient(id: string): Promise<{ freed: number }> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(id)}/free`, { method: 'POST' }))
}

/** One task, archived or not, so a link to it always opens. */
export async function fetchTaskClient(id: string): Promise<TaskItem> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(id)}`))
}

/** The parent, sub-tasks, dependencies and dependents of a task, archived ones included. */
export async function fetchRelatedTasksClient(id: string): Promise<TaskItem[]> {
  const res: { tasks: TaskItem[] } = await readJson(await hqFetch(`/api/tasks/${encodeURIComponent(id)}/related`))
  return res.tasks
}

/** Most tasks one archive request takes; the server refuses more. */
export const SHELVE_BATCH = 500

export interface ShelveSkip {
  task: string
  reason: string
}

export interface ShelveResult {
  changed: string[]
  skipped: ShelveSkip[]
}

async function shelveRequest(path: 'shelve' | 'unshelve', ids: readonly string[]): Promise<ShelveResult> {
  const total: ShelveResult = { changed: [], skipped: [] }
  for (let at = 0; at < ids.length; at += SHELVE_BATCH) {
    const part: ShelveResult = await readJson(
      await hqFetch(`/api/tasks/${path}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids: ids.slice(at, at + SHELVE_BATCH) }),
      })
    )
    total.changed.push(...part.changed)
    total.skipped.push(...part.skipped)
  }
  return total
}

/** Hides tasks from the lists. Agents, the queue and the graph still see them. */
export const shelveTasksClient = (ids: readonly string[]) => shelveRequest('shelve', ids)
export const unshelveTasksClient = (ids: readonly string[]) => shelveRequest('unshelve', ids)

export interface SweepScope {
  space_id?: string
  initiative_id?: string
}

export interface SweepResult {
  matched: number
  /** Ids archived, empty on a dry run. Pass them to `unshelveTasksClient` to undo. */
  changed: string[]
  dry_run: boolean
}

/** Archives completed tasks older than `olderThanDays`, or only counts them with `dryRun`. */
export async function shelveCompletedClient(
  olderThanDays: number,
  dryRun: boolean,
  scope: SweepScope = {}
): Promise<SweepResult> {
  return readJson(
    await hqFetch('/api/tasks/shelve-completed', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ older_than_days: olderThanDays, dry_run: dryRun, ...scope }),
    })
  )
}

/** Archives or unarchives a list. Its tasks are not touched. `open_tasks` is how many are unfinished. */
export async function shelveInitiativeClient(
  id: string,
  shelved: boolean
): Promise<{ id: string; name: string; shelved_at: string | null; open_tasks: number }> {
  return readJson(
    await hqFetch(`/api/initiatives/${encodeURIComponent(id)}/shelf`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ shelved }),
    })
  )
}

export interface StaleTaskItem {
  task_id: string
  display_id: string
  title: string
  idle_hours: number
  last_activity_at: string
}

/** In-progress tasks nobody holds or has touched for the stale window. Reporting only. */
export async function fetchStaleTasksClient(): Promise<{ stale_after_hours: number; tasks: StaleTaskItem[] }> {
  return readJson(await hqFetch('/api/tasks/stale'))
}

/** What the last session on a task left for the next one. */
export interface TaskCheckpointItem {
  id: number
  actor: string
  summary: string
  next_step: string
  open_questions: string
  files: string[]
  /** Older checkpoints and older servers do not send it. */
  suggested_skills?: string[]
  created_at: string
}

export async function fetchTaskCheckpointClient(taskId: string): Promise<{ checkpoint: TaskCheckpointItem | null }> {
  return readJson(await hqFetch(`/api/tasks/${encodeURIComponent(taskId)}/checkpoint`))
}
