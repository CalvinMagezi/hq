import { OctagonX, TriangleAlert } from 'lucide-react'
import { useState } from 'react'
import { t, tn } from '~/strings'
import { fetchTeams, memberState, stopCount, stopTeam, teamTitle, type Team, type TeamMember } from '~/lib/teamsApi'
import { Sheet } from '../ui/Sheet'
import { ErrorText } from './ErrorText'
import { usePolled } from './usePolled'

const TEAM_EVENTS = ['helpers:change', 'sessions:sync'] as const
/** Only the fallback: the socket events above reload it. */
const TEAMS_POLL_MS = 15_000

/** What a team is doing now, in one line: how many work, how many wait on the person. */
export function teamLine(team: { state: Team['state']; live: number; waiting: number }): string {
  if (team.state === 'settled') return t('teams_settled')
  if (team.live === 0) return t('teams_quiet')
  return [tn('teams_working', team.live), team.waiting > 0 ? tn('teams_waiting', team.waiting) : null].filter(Boolean).join(' · ')
}

function Member({ m }: { m: TeamMember }) {
  return (
    <li className="teams-member" data-working={m.working || undefined}>
      <span className="teams-ini" aria-hidden="true">
        {m.initials}
      </span>
      <span className="teams-who">
        <b className="a-body-sm">
          {m.label}
          {m.lead && <span className="a-cap a-muted"> · {t('teams_lead')}</span>}
        </b>
        <span className={`a-cap ${m.waiting ? 'a-warn-t' : 'a-muted'}`}>
          {[m.purpose, memberState(m)].filter(Boolean).join(' · ')}
        </span>
        {m.line && <span className="a-cap">{t('teams_member_said', { line: m.line })}</span>}
        {m.next && <span className="a-cap a-muted">{t('teams_member_next', { line: m.next })}</span>}
      </span>
    </li>
  )
}

function StopTeamDialog({ team, onClose, onStopped }: { team: Team; onClose: () => void; onStopped: () => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [note, setNote] = useState<string | null>(null)
  const close = () => {
    if (!busy) onClose()
  }
  const stop = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await stopTeam(team.id)
      onStopped()
      if (r.failed.length > 0) setNote(t('teams_stop_partial', { n: r.failed.length }))
      else onClose()
    } catch (e) {
      setError(t('teams_stop_failed', { reason: e instanceof Error ? e.message : '' }))
    } finally {
      setBusy(false)
    }
  }
  const footer = note ? (
    <button type="button" onClick={close} className="a-btn">
      {t('stop_everything_done')}
    </button>
  ) : (
    <>
      <button type="button" onClick={close} disabled={busy} className="a-btn secondary">
        {t('teams_stop_keep')}
      </button>
      <button type="button" onClick={() => void stop()} disabled={busy} aria-busy={busy || undefined} className="a-btn danger">
        {busy ? t('confirm_busy_stopping') : t('teams_stop')}
      </button>
    </>
  )
  return (
    <Sheet title={t('teams_stop_title')} onClose={close} busy={busy} footer={footer}>
      <div className="flex flex-col gap-3">
        <p className="a-body-b">{teamTitle(team)}</p>
        {note ? <p role="status" className="a-body-sm">{note}</p> : <p className="a-body-sm">{tn('teams_stop_body', stopCount(team))}</p>}
        {error && <ErrorText>{error}</ErrorText>}
      </div>
    </Sheet>
  )
}

function TeamCard({ team, onStop }: { team: Team; onStop: () => void }) {
  const hidden = team.member_count - team.members.length
  return (
    <li className="a-card teams-card" data-state={team.state} data-needs={team.waiting > 0 || undefined}>
      <div className="a-card-head">
        <b className="min-w-0 break-words">{teamTitle(team)}</b>
      </div>
      <p className={`a-body-sm ${team.waiting > 0 ? 'a-warn-t' : 'a-muted'}`}>{teamLine(team)}</p>
      {team.rollup_note && <p className="a-cap a-muted">{t('teams_rollup_ready')}</p>}
      <ul className="teams-members">
        {team.members.map((m) => (
          <Member key={`${m.kind}-${m.id}`} m={m} />
        ))}
      </ul>
      {hidden > 0 && <p className="a-cap a-muted">{tn('teams_more', hidden)}</p>}
      {team.live > 0 && (
        <button
          type="button"
          onClick={onStop}
          className="a-btn quiet compact"
          style={{ alignSelf: 'flex-start', color: 'var(--danger)' }}
          aria-label={t('teams_stop_named', { name: teamTitle(team) })}
        >
          <OctagonX className="a-ic sm" aria-hidden="true" />
          {t('teams_stop')}
        </button>
      )}
    </li>
  )
}

/** The teams of helpers, above the allowances on the Helpers page. It draws nothing while there is no team. */
export function TeamsStrip() {
  const teams = usePolled('teams', fetchTeams, TEAMS_POLL_MS, true, true, TEAM_EVENTS)
  const [stopping, setStopping] = useState<Team | null>(null)
  const list = teams.data ?? []
  if (list.length === 0 && !teams.error) return null
  return (
    <section className="teams" aria-label={t('teams_aria')}>
      <p className="a-grp">
        {t('teams_title')}
        <span className="a-count">{list.length}</span>
      </p>
      {teams.error && !teams.data && (
        <p className="a-stale" role="status">
          <TriangleAlert className="a-ic" aria-hidden="true" />
          <span>{t('teams_failed', { reason: teams.error })}</span>
        </p>
      )}
      <ul className="teams-list">
        {list.map((team) => (
          <TeamCard key={team.id} team={team} onStop={() => setStopping(team)} />
        ))}
      </ul>
      {stopping && <StopTeamDialog team={stopping} onClose={() => setStopping(null)} onStopped={() => void teams.refresh()} />}
    </section>
  )
}
