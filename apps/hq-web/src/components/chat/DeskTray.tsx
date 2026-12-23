import { peekOnClick } from '~/lib/peek'
import { Link } from '@tanstack/react-router'
import { activityWord } from '~/lib/helperView'
import { agentName } from '~/lib/names'
import type { HarnessSession } from '~/lib/sessionsApi'
import { parseSqliteUtc } from '~/lib/tasksApi'
import { shortAge } from '~/lib/time'
import { needsYou, sessionTitle } from '~/lib/workbench'
import { t } from '~/strings'

export const MAX_DESK_ROWS = 4

export type DeskState = 'waiting' | 'working' | 'done' | 'quiet'

const DESK_RANK: Record<DeskState, number> = {
  waiting: 0,
  working: 1,
  done: 2,
  quiet: 3,
}

const SHORT_AGENT_NAMES: Record<string, string> = {
  'claude-code': 'Claude',
  'github-copilot': 'Copilot',
}

export interface DeskRow {
  session: HarnessSession
  state: DeskState
}

export interface DeskSummary {
  rows: DeskRow[]
  overflowCount: number
  overflowState: 'waiting' | 'working' | 'other'
}

/** Short agent label for the compact tray row, falling back to the full display name. */
export function shortAgentName(harness: string): string {
  return SHORT_AGENT_NAMES[harness] ?? agentName(harness)
}

/** Classifies a running session into the four tray states. */
export function deskState(s: HarnessSession): DeskState {
  if (needsYou(s)) return 'waiting'
  if (s.agent_status === 'done' || s.settle?.state === 'done' || s.settle?.state === 'closing') return 'done'
  if (s.agent_status === 'idle') return 'quiet'
  return 'working'
}

const activityAt = (s: HarnessSession) => s.last_seen_at ?? s.created_at

/** Orders running sessions (waiting first, then working, then the rest) and caps the list. */
export function selectDeskRows(sessions: HarnessSession[], limit: number = MAX_DESK_ROWS): DeskSummary {
  const running = sessions.filter((s) => s.status === 'running' && !s.archived)
  const sorted = running
    .map((session): DeskRow => ({ session, state: deskState(session) }))
    .sort((a, b) => DESK_RANK[a.state] - DESK_RANK[b.state] || activityAt(b.session).localeCompare(activityAt(a.session)))
  const rows = sorted.slice(0, limit)
  const hidden = sorted.slice(limit)
  const overflowState = hidden.some((r) => r.state === 'waiting')
    ? 'waiting'
    : hidden.some((r) => r.state === 'working')
      ? 'working'
      : 'other'
  return { rows, overflowCount: hidden.length, overflowState }
}

function deskStatusLine(s: HarnessSession): string {
  const detail = s.detail?.trim()
  if (detail) return detail
  const summary = s.settle?.report?.summary?.trim()
  if (summary) return summary
  return activityWord(s)
}

function overflowText(count: number, state: DeskSummary['overflowState']): string {
  if (state === 'waiting') return t('chat_desks_more_waiting', { n: count })
  if (state === 'working') return t('chat_desks_more_working', { n: count })
  return t('chat_desks_more', { n: count })
}

export interface DeskTrayProps {
  sessions: HarnessSession[]
  nowMs?: number
}

/** Running coding sessions shown in the Helpers sheet. */
export function DeskTray({ sessions, nowMs }: DeskTrayProps) {
  const { rows, overflowCount, overflowState } = selectDeskRows(sessions)
  if (rows.length === 0) return null

  return (
    <div className="hq-desk-wrap" data-testid="desk-tray">
      <p className="a-grp">
        {t('chat_desks_header')} <em className="a-count">{rows.length + overflowCount}</em>
      </p>
      <section className="hq-desk-tray" aria-label={t('chat_desks_header')}>
        <ul className="hq-desk-list">
          {rows.map(({ session, state }) => {
            const age = shortAge(parseSqliteUtc(activityAt(session)), nowMs)
            return (
              <li key={session.id}>
                <Link to="/helpers/$id" params={{ id: session.id }} className="hq-desk-row" data-desk-state={state} onClick={peekOnClick({ kind: 'helper', id: session.id })}>
                  <span className={`hq-desk-bar is-${state}`} aria-hidden="true" />
                  <span className="hq-desk-agent a-cap a-muted">{shortAgentName(session.harness)}</span>
                  <b className="hq-desk-label a-body-sm-b">{sessionTitle(session)}</b>
                  <span className={`hq-desk-status a-cap ${state === 'waiting' ? 'a-warn-t' : 'a-muted'}`}>
                    {deskStatusLine(session)}
                  </span>
                  {age && <span className="hq-desk-age a-cap a-muted">{age}</span>}
                </Link>
              </li>
            )
          })}
        </ul>
        {overflowCount > 0 && (
          <Link to="/helpers" className="hq-desk-more a-cap a-muted" data-testid="desk-tray-more">
            {overflowText(overflowCount, overflowState)}
          </Link>
        )}
      </section>
    </div>
  )
}
