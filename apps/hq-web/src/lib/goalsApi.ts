import { hqJson } from './hqAuth'

/** One done line as it reads now. */
export interface GoalLine {
  line: number
  text: string
  target: number
  value: number
  passed: boolean
  paused: boolean
  detail: string
}

/** What is happening on a goal this minute (`now` in crates/hq-tools/src/goals/view.rs). */
export interface GoalNow {
  kind: 'setup' | 'ready' | 'met' | 'dropped' | 'needs_you' | 'paused' | 'working' | 'out_of_starts' | 'on_hold' | 'waiting_outside' | 'idle'
  working: { step: string; agent: string | null; computer: string | null; since: number }[]
  /** What is holding the goal up, worst first. Absent from an HQ that does not say. */
  blockers?: { step: string; why: string; next: string; you: boolean }[]
  next: string | null
  updated_at: number | null
}

export interface GoalSummary {
  id: string
  title: string
  state: string
  lines: GoalLine[]
  open_tasks: number
  waiting_on_you: { ask_id: string; title: string }[]
  pause_reason: string | null
  providers: string[]
  now: GoalNow
}

export interface GoalTaskRow {
  task: string
  title: string
  status: string
  held_by: string | null
  passed_check: boolean
  line: number
}

export interface GoalPostRow {
  id: number
  author: string
  kind: string
  body: string
  task: string | null
  source: string | null
}

export interface Goal extends GoalSummary {
  why: string
  steering: string[]
  holding: string | null
  tasks: GoalTaskRow[]
  board: GoalPostRow[]
  history: { kind: string; text: string; at: number }[]
  outside_agent_instruction: string
  watch: {
    repeats_filed: number
    lines_later_false: number
    posts_per_finished_task: number | null
    helper_allowance_used_pct: number
    cards_waiting: number
    set_aside_as_extra: number
  }
}

export const GOALS_KEY = ['goals'] as const

/** Starts a goal again: a running one is paused first, which is what gives it a fresh allowance. */
export const keepGoing = async (id: string) => {
  await actOnGoal(id, 'pause')
  return actOnGoal(id, 'resume')
}

/** Running goals first, then the ones that are paused or still a draft, then the finished. */
export function sortGoals(goals: GoalSummary[]): GoalSummary[] {
  const rank = (state: string) => (state === 'met' || state === 'dropped' ? 2 : state === 'paused' || state === 'draft' || state === 'clarifying' || state === 'ready' ? 1 : 0)
  return [...goals].sort((a, b) => rank(a.state) - rank(b.state))
}

export const fetchGoals = () => hqJson<{ goals: GoalSummary[] }>('/api/goals')

export const fetchGoal = (id: string) => hqJson<Goal>(`/api/goals/${encodeURIComponent(id)}`)

export type GoalAct = 'pause' | 'resume' | 'drop'

export const actOnGoal = (id: string, act: GoalAct) => hqJson<Goal>(`/api/goals/${encodeURIComponent(id)}/${act}`, 'POST')

export const steerGoal = (id: string, text: string) => hqJson<Goal>(`/api/goals/${encodeURIComponent(id)}/steer`, 'POST', { text })
