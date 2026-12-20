// Teams of helpers: the one read the Helpers page and the phone share, and the one stop for a whole team.
// The server decides what a team is and whether it is working; nothing here re-derives a state.

import { hqJson } from '~/lib/hqAuth'
import { t } from '~/strings'

export type TeamState = 'working' | 'settled' | 'quiet'

export interface TeamMember {
  /** A coding-agent session, or an in-process look-up HQ runs itself. */
  kind: 'session' | 'run'
  id: string
  label: string
  harness: string
  initials: string
  /** Remaining allowance of the member's lane, or null when it cannot be read. */
  quota: { remaining_percent?: number | null } | null
  /** What it was started to do: explorer, builder, reviewer. */
  purpose: string
  status: string
  working: boolean
  waiting: boolean
  lead: boolean
  /** The first line of what it last said, and its next step. Either may be absent. */
  line: string | null
  next: string | null
}

export interface Team {
  id: string
  goal: string | null
  state: TeamState
  lead: string
  folder: string | null
  branch: string | null
  rollup_note: string | null
  has_rollup_card: boolean
  /** Helpers working now, and how many of them wait on the person. */
  live: number
  waiting: number
  member_count: number
  members: TeamMember[]
}

export interface StopTeamResult {
  team: string
  helpers_stopped: number
  runs_cancelled: number
  failed: string[]
}

export const fetchTeams = async (): Promise<Team[]> => (await hqJson<{ teams: Team[] }>('/api/teams')).teams

export const stopTeam = (id: string): Promise<StopTeamResult> => hqJson(`/api/teams/${encodeURIComponent(id)}/stop`, 'POST')

/** The goal's first line, or a plain name when the team has none. */
export function teamTitle(team: Pick<Team, 'goal'>): string {
  const line = (team.goal ?? '').split('\n').map((l) => l.trim()).find(Boolean)
  return line ?? t('teams_no_goal')
}

/** How many helpers a stop reaches: the ones working now. */
export const stopCount = (team: Pick<Team, 'live'>): number => team.live

/** What one member is doing, in a word: working, waiting on the person, done. */
export function memberState(m: Pick<TeamMember, 'working' | 'waiting' | 'status'>): string {
  if (m.waiting) return t('teams_member_waiting')
  if (m.working) return t('teams_member_working')
  return m.status === 'running' || m.status === 'done' || m.status === 'completed' ? t('teams_member_done') : t('teams_member_ended')
}
