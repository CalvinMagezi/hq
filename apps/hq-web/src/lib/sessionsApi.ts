import { hqJson } from './hqAuth'
import type { TaskStatus } from './tasksApi'
import type { ServerAnswer } from './autoAnswers'
import { searchNotes } from '~/lib/vaultApi'

export type SessionStatus = 'running' | 'exited' | 'stopped' | 'orphaned'
export type AgentStatus = 'idle' | 'working' | 'blocked' | 'done'

/** A coding-agent session a chat is watching. Timestamps are SQLite UTC strings. */
export interface WatchedSession {
  id: string
  /** Present while the owner's approval to run this helper with its sandbox off is in force. `level` is `off` (saved logins visible, HQ walled) or `none` (nothing walled). Times are unix seconds. */
  unsandboxed?: { level: 'off' | 'none'; since: number; expires_at: number }
  harness: string
  label: string
  host: string
  cwd: string
  status: SessionStatus
  agent_status: AgentStatus | null
  last_seen_at: string | null
  /** HQ answers the agent and approves its prompts toward the task's goal. */
  drive: boolean
  /** Whether HQ is driving the session or only watching it. */
  mode: 'drive' | 'observe'
  /** What the session is for, and what would show it is done. Drive needs both to be specific. */
  goal: string | null
  done_criteria: string | null
  /** Why Drive cannot be on yet: empty when the goal and definition of done pass the gate. */
  drive_blocked_by: string[]
  /** Why a limit or the gate last switched Drive off; null while Drive is on or the user switched it off. */
  drive_off_reason: string | null
  /** Instructions HQ has sent since Drive was last switched on by the user. */
  nudges_sent: number
  pending_wake: string | null
  /** Where a finished helper stands; absent or null while it works. HQ closes it by itself unless it keeps it. */
  settle?: SettleView | null
  last_driven_at: string | null
  created_at: string
  task: { id: string; display_id: string; title: string; status: TaskStatus } | null
}

/** A finished helper HQ has not closed yet: done and waiting for HQ's decision, closing by itself, or kept open on purpose. */
export interface SettleView {
  state: 'done' | 'closing' | 'kept'
  /** Seconds until the automatic close while closing. */
  closes_in_secs: number | null
  /** What the helper said with report_done: its own words and the paths it named. */
  report: { summary: string; artifacts: string[] } | null
}

/** Why the backend posted a message into a chat on a session's behalf. */
export interface DriverMeta {
  sessionId: string
  reason: string
  mode: 'update' | 'drive'
}

/** A watched session waiting on someone: blocked at a prompt, or with a wake HQ has not handled yet. */
export const needsAttention = (s: WatchedSession) =>
  s.status === 'running' && (s.agent_status === 'blocked' || (s.pending_wake !== null && s.pending_wake !== 'finish_ping'))

const sessionPath = (id: string) => `/api/harness-sessions/${encodeURIComponent(id)}`

export const sessionsApi = {
  listForThread: async (threadId: string): Promise<WatchedSession[]> => {
    const res = await hqJson<{ sessions?: WatchedSession[] }>(`/api/threads/${encodeURIComponent(threadId)}/sessions`)
    return res.sessions ?? []
  },

  setDrive: async (id: string, drive: boolean): Promise<WatchedSession> => {
    const res = await hqJson<{ session: WatchedSession }>(`${sessionPath(id)}/drive`, 'POST', { drive })
    return res.session
  },

  unwatch: (id: string): Promise<{ ok: boolean }> => hqJson(`${sessionPath(id)}/unwatch`, 'POST'),
}

/** A registry row with its live state, as the global Sessions page lists it. */
export interface HarnessSession extends WatchedSession {
  agent_name: string
  /** The chat watching it; null means nobody does, so it can be adopted. */
  owner_thread: string | null
  /** Hidden from the default list; only a session that is not running can be archived. */
  archived: boolean
  /** What a helper that has ended said with report_done, in its own words; absent while it runs (see `settle`). */
  done_report?: { summary: string; artifacts: string[]; unsure?: string[] } | null
  /** Whether a running session's agent exists right now; null when its host could not be asked. */
  alive?: boolean | null
  /** False when the host is unreachable (the agent state is then unknown, not exited). */
  reachable?: boolean
  detail?: string
  /** The dialog a blocked agent waits at, when the host can read it (shortened; `pending()` has it whole). */
  pending?: PendingDialog
  /** The number an answer to `pending` must name; a new dialog gets a new one. */
  pending_seq?: number
}

/** Whole minutes left of an approval at `nowMs`, at least 1 while it is in force. */
export function unsandboxedMinutesLeft(u: NonNullable<WatchedSession['unsandboxed']>, nowMs: number = Date.now()): number {
  return Math.max(1, Math.ceil((u.expires_at * 1000 - nowMs) / 60000))
}

/** What a dialog asks about. */
export type DialogKind = 'command' | 'edit' | 'path' | 'question' | 'trust' | 'other'

export interface DialogOption {
  id: number
  label: string
  /** Picking it lets the agent do this again later without asking. */
  remember: boolean
  /** Picking it opens a text field instead of answering; decline with a message instead. */
  typed: boolean
  /** The agent's cursor is on it. */
  selected: boolean
}

export interface PendingDialog {
  kind: DialogKind
  question: string | null
  /** The command, file or path the dialog is about. */
  command: string | null
  options: DialogOption[]
  truncated: boolean
  cwd?: string | null
  loses?: boolean
  verb?: string | null
}

export interface AnswerPayload {
  seq: number
  option?: number
  decline?: boolean
  /** With decline: sent to the agent as its next prompt once the dialog is gone. */
  message?: string
}

export interface AnswerReport {
  registered: boolean
  /** The dialog was still open after the answer. */
  not_registered?: boolean
  note?: string
}

export interface SessionFilters {
  task_id?: string
  status?: SessionStatus
  host?: string
  include_archived?: boolean
}

export interface ScreenText {
  session_id: string
  /** `live` while the agent runs, `snapshot` for the last text stored after it ended. */
  source: 'live' | 'snapshot'
  /** True when the lines carry ANSI color sequences. */
  styled?: boolean
  lines: string[]
}

export type SendPayload = { text: string; keys?: undefined } | { keys: string[]; text?: undefined }

export interface AdoptResult {
  session: HarnessSession
  thread_id: string
  created_thread: boolean
  already_watched: boolean
}

/** Keys the send box offers for answering a dialog; the host's logical key names. */
export const QUICK_KEYS = ['enter', 'esc', 'up', 'down', 'y', 'n'] as const

/** Kills what the agent is doing, so the send box asks for a second tap before sending it. */
export const INTERRUPT_KEY = 'ctrl+c'

/** The server accepts only logical key names like these (see validate_keys in hq-tools). */
export const KEY_NAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9+_-]{0,31}$/

const queryString = (filters: SessionFilters) => {
  const q = new URLSearchParams()
  for (const [k, v] of Object.entries(filters)) if (v) q.set(k, String(v))
  const s = q.toString()
  return s ? `?${s}` : ''
}

/** The command that lists the agents on the session's machine. A remote host's name is used as the ssh target. */
export function attachCommand(s: Pick<HarnessSession, 'host'>): string {
  const own = s.host === 'local' || s.host === 'native'
  return own ? 'hq host status' : `ssh ${s.host} hq host status`
}

/** The session is blocked at a dialog, so text is refused and keys must answer it. */
export const isBlocked = (s: Pick<HarnessSession, 'status' | 'agent_status'>) =>
  s.status === 'running' && s.agent_status === 'blocked'

/** Whether anything can be typed into the session right now. */
export const canSend = (s: Pick<HarnessSession, 'status' | 'alive' | 'reachable'>) =>
  s.status === 'running' && s.alive !== false && s.reachable !== false

export interface HostWorkspace {
  root: string
  os: string
  wsl: boolean
  explorer_path: string
}

/** Why a computer refuses to start agents; only `hq host unlock` on that computer lifts it. */
export interface HostLockdown {
  reason: string
  /** `operator`, `cli` or `breaker` (too many agents started at once). */
  source: string
  /** Seconds since the Unix epoch. */
  at: number
}

export interface WorkbenchHost {
  host: string
  reachable: boolean
  host_version?: string
  workspace?: HostWorkspace
  workspace_error?: string
  error?: string
  lockdown?: HostLockdown | null
  /** The agents this computer can start; null or missing when it cannot say. */
  agents?: string[] | null
}

/** A note or task a helper starts connected to. */
export interface AttachHit {
  id: string
  title: string
}

export type AttachSearcher = (query: string) => Promise<AttachHit[]>

/** What the emergency stop did on each computer; an unreachable one is not locked. */
export interface LockdownResult {
  all_locked: boolean
  hosts: { host: string; locked: boolean; lockdown?: HostLockdown; error?: string }[]
}

export interface WorkbenchHosts {
  hosts: WorkbenchHost[]
  harnesses: string[]
  /** Each harness's category; a harness missing here is treated as a coding agent. */
  categories?: Record<string, AgentCategory>
}

export interface DirEntry {
  name: string
  path: string
}

export interface DirListing {
  path: string
  parent: string | null
  dirs: DirEntry[]
  truncated: boolean
}

export interface SpawnInput {
  harness: string
  host?: string
  folder?: string
  new_folder?: string
  prompt?: string
  label?: string
  /** What the session is for; omitted means the agent's default (code for a coding agent, general otherwise). */
  purpose?: Purpose
  /** Work on this branch in a git worktree of its own instead of in the folder itself. */
  branch?: string
  /** The HQ task it works on; the task then records what it does (WR17). */
  task_id?: string
  /** A vault note to add to its first message. */
  note?: string
  /** A GitHub repository, as owner/name, to work in. */
  repo?: string
}

/** Coding agents edit code; general-purpose agents (Hermes, OpenClaw) never take code work. */
export type AgentCategory = 'coding' | 'general_purpose'
export type Purpose = 'code' | 'monitor' | 'research' | 'review' | 'general'
/** The purposes a general-purpose agent can be started for, in menu order. */
export const GENERAL_PURPOSES: Purpose[] = ['general', 'research', 'review', 'monitor']

/** What launching, stopping or resuming reports back. `blocked` means the agent is waiting at a dialog. */
export interface LaunchReport {
  session_id: string
  harness: string
  host: string
  cwd: string
  status: SessionStatus
  agent_status: AgentStatus | null
  category?: AgentCategory
  purpose?: Purpose
  blocked?: { screen: string; next: string }
  note?: string
}

const hostPath = (host: string) => `/api/workbench/hosts/${encodeURIComponent(host)}`

export const workbenchApi = {
  hosts: (): Promise<WorkbenchHosts> => hqJson('/api/workbench/hosts'),

  dirs: (host: string, path = ''): Promise<DirListing> =>
    hqJson(`${hostPath(host)}/dirs${path ? `?path=${encodeURIComponent(path)}` : ''}`),

  createDir: (host: string, body: { parent?: string; name: string }): Promise<{ path: string }> =>
    hqJson(`${hostPath(host)}/dirs`, 'POST', body),

  spawn: (input: SpawnInput): Promise<LaunchReport> => hqJson('/api/harness-sessions', 'POST', input),

  /** Stops every agent on one computer, or on all of them when `host` is left out. */
  lockdown: (body: { reason?: string; host?: string }): Promise<LockdownResult> =>
    hqJson('/api/workbench/lockdown', 'POST', body),
}

const ATTACH_RESULTS = 6

export const attachSearch = {
  notes: async (query: string): Promise<AttachHit[]> =>
    (await searchNotes(query)).results.slice(0, ATTACH_RESULTS).map((hit) => ({ id: hit.notePath, title: hit.title || hit.notePath })),
  tasks: async (query: string): Promise<AttachHit[]> => {
    const res = await hqJson<{ tasks?: { display_id: string; title: string; status: string }[] }>(
      `/api/tasks?top_level_only=true&limit=${ATTACH_RESULTS}&search=${encodeURIComponent(query)}`,
    )
    return (res.tasks ?? []).filter((task) => task.status !== 'complete').map((task) => ({ id: task.display_id, title: task.title || task.display_id }))
  },
}

export const globalSessionsApi = {
  list: async (filters: SessionFilters = {}): Promise<HarnessSession[]> => {
    const res = await hqJson<{ sessions?: HarnessSession[] }>(`/api/harness-sessions${queryString(filters)}`)
    return res.sessions ?? []
  },

  /** What HQ answered on its own for this helper (Drive, a command policy); the owner's own answers are left out. */
  answers: async (id: string): Promise<ServerAnswer[]> =>
    (await hqJson<{ answers?: ServerAnswer[] }>(`${sessionPath(id)}/answers`)).answers ?? [],

  get: async (id: string): Promise<HarnessSession> => (await hqJson<{ session: HarnessSession }>(sessionPath(id))).session,

  screen: (id: string, lines: number, styled = false): Promise<ScreenText> =>
    hqJson(`${sessionPath(id)}/screen?lines=${lines}${styled ? '&styled=true' : ''}`),

  screenStreamPath: (id: string, lines: number): string => `${sessionPath(id)}/screen/stream?lines=${lines}`,

  send: (id: string, payload: SendPayload): Promise<{ sent?: string; keys?: string[]; note?: string }> =>
    hqJson(`${sessionPath(id)}/send`, 'POST', payload),

  /** Answer the dialog numbered `seq` by option; refused (409) once the agent shows another one. */
  answer: (id: string, payload: AnswerPayload): Promise<AnswerReport> => hqJson(`${sessionPath(id)}/answer`, 'POST', payload),

  adopt: (id: string, threadId?: string): Promise<AdoptResult> =>
    hqJson(`${sessionPath(id)}/adopt`, 'POST', threadId ? { thread_id: threadId } : {}),

  stop: (id: string): Promise<LaunchReport> => hqJson(`${sessionPath(id)}/stop`, 'POST'),

  /** Pauses the helper and the helpers started for it: stopped with their work kept, and nothing the job's card pre-approved applies. Resume lifts it. */
  pause: (id: string): Promise<{ paused: string[]; not_stopped_yet: string[] }> => hqJson(`${sessionPath(id)}/pause`, 'POST'),

  /** Takes back the approval for a start with the sandbox off. The helper is stopped; a resume is sandboxed. */
  revokeUnsandboxed: (id: string): Promise<{ session_id: string; revoked: boolean; stopped: boolean }> =>
    hqJson(`${sessionPath(id)}/revoke-unsandboxed`, 'POST'),

  resume: (id: string, prompt?: string): Promise<LaunchReport> =>
    hqJson(`${sessionPath(id)}/resume`, 'POST', prompt ? { prompt } : {}),

  rename: (id: string, label: string): Promise<unknown> => hqJson(`${sessionPath(id)}/rename`, 'POST', { label }),

  archive: (id: string, archived: boolean): Promise<unknown> => hqJson(`${sessionPath(id)}/archive`, 'POST', { archived }),
}
