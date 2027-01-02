import { Link } from '@tanstack/react-router'
import type { Goal, GoalNow as Now, GoalSummary } from '~/lib/goalsApi'
import { agentName, computerName } from '~/lib/names'
import { relTime } from '~/lib/time'
import { t, tn, type StringKey } from '~/strings'

/** The few words a row says about a goal. */
const SHORT: Record<Now['kind'], StringKey> = {
  setup: 'goals_state_draft',
  ready: 'goals_state_ready',
  met: 'goals_state_met',
  dropped: 'goals_state_dropped',
  needs_you: 'goals_state_waiting_on_you',
  paused: 'goals_state_paused',
  working: 'goals_now_working',
  out_of_starts: 'goals_state_stopped',
  on_hold: 'goals_state_on_hold',
  waiting_outside: 'goals_state_waiting_outside',
  idle: 'goals_state_idle',
}

const HEAD: Record<Now['kind'], StringKey> = {
  setup: 'goals_now_setup',
  ready: 'goals_now_ready',
  met: 'goals_now_met',
  dropped: 'goals_now_dropped',
  needs_you: 'goals_now_needs_you',
  paused: 'goals_now_paused',
  working: 'goals_now_working',
  out_of_starts: 'goals_now_out',
  on_hold: 'goals_now_on_hold',
  waiting_outside: 'goals_now_outside',
  idle: 'goals_now_idle',
}

const WARN = new Set<Now['kind']>(['needs_you', 'out_of_starts', 'on_hold', 'idle'])
const OFF = new Set<Now['kind']>(['setup', 'ready', 'paused', 'dropped', 'waiting_outside'])

export const shortState = (kind: Now['kind']) => t(SHORT[kind] ?? 'goals_state_active')

export const dotClass = (kind: Now['kind']) => `a-dot ${WARN.has(kind) ? 'warn' : OFF.has(kind) ? 'off' : ''}`

function body(goal: Goal | GoalSummary): string {
  const { kind, working } = goal.now
  switch (kind) {
    case 'working':
      return tn('goals_now_working_body', working.length)
    case 'needs_you':
      return t('goals_now_needs_you_body')
    case 'out_of_starts':
      return t('goals_now_out_body')
    case 'paused':
      return goal.pause_reason ?? ''
    case 'on_hold':
      return t('goals_now_on_hold_body')
    case 'idle':
      return t('goals_now_idle_body')
    case 'ready':
      return t('goals_now_ready_body')
    case 'setup':
      return t('goals_setup_hint', { id: goal.id })
    default:
      return ''
  }
}

function helperLine(h: Now['working'][number]) {
  const age = relTime(h.since * 1000)
  return h.agent && h.computer
    ? t('goals_now_helper', { agent: agentName(h.agent), computer: computerName(h.computer), age })
    : t('goals_now_helper_started', { age })
}

/** The first thing on a goal's page: who is on it, whether the owner is needed, and what to tap. */
export function GoalNow({ goal, busy, onKeepGoing, onResume }: { goal: Goal; busy: boolean; onKeepGoing: () => void; onResume: () => void }) {
  const { kind, working, updated_at, blockers = [] } = goal.now
  const text = body(goal)
  const nothingNeeded = (kind === 'working' || kind === 'idle' || kind === 'waiting_outside') && !blockers.some((b) => b.you)
  return (
    <section className="a-card" aria-label={t(HEAD[kind])} data-testid="goal-now">
      <div className="flex items-center gap-2">
        <i className={dotClass(kind)} />
        <b className="a-body-b">{t(HEAD[kind])}</b>
      </div>
      {text && <span className="a-body-sm">{text}</span>}
      {working.map((h) => (
        <div key={`${h.step}-${h.since}`} className="flex flex-col">
          <span className="a-body-sm">{h.step}</span>
          <span className="a-cap a-muted">{helperLine(h)}</span>
        </div>
      ))}
      {blockers.length > 0 && <b className="a-label">{t('goals_blockers')}</b>}
      {blockers.map((b) => (
        <div key={`${b.step}-${b.why}`} className="flex flex-col" data-testid="goal-blocker">
          <span className="a-body-sm">{b.step}</span>
          <span className="a-cap a-muted">{b.why}</span>
          <span className={`a-cap ${b.you ? 'a-warn-t' : 'a-muted'}`}>{b.next}</span>
        </div>
      ))}
      {updated_at !== null && <span className="a-cap a-muted">{t('goals_updated', { age: relTime(updated_at * 1000) })}</span>}
      {goal.waiting_on_you.map((w) => (
        <Link key={w.ask_id} to="/inbox" className="a-btn">
          {w.title}
        </Link>
      ))}
      {kind === 'out_of_starts' && (
        <button type="button" className="a-btn" disabled={busy} onClick={onKeepGoing}>
          {t('goals_now_out_action')}
        </button>
      )}
      {kind === 'paused' && (
        <button type="button" className="a-btn" disabled={busy} onClick={onResume}>
          {t('goals_resume')}
        </button>
      )}
      {nothingNeeded && goal.waiting_on_you.length === 0 && <span className="a-body-sm">{t('goals_now_nothing_needed')}</span>}
    </section>
  )
}
