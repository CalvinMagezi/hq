import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useSearch } from '@tanstack/react-router'
import { ArrowLeft, Target } from 'lucide-react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { GOALS_KEY, actOnGoal, fetchGoal, fetchGoals, sortGoals, steerGoal, type Goal, type GoalSummary } from '~/lib/goalsApi'
import { toastNotice } from '~/lib/toast'
import { t, type StringKey } from '~/strings'

const POLL_MS = 20_000

const STATE_LABEL: Record<string, StringKey> = {
  draft: 'goals_state_draft',
  clarifying: 'goals_state_draft',
  ready: 'goals_state_ready',
  active: 'goals_state_active',
  waiting_on_owner: 'goals_state_waiting_on_you',
  waiting_outside: 'goals_state_waiting_outside',
  paused: 'goals_state_paused',
  met: 'goals_state_met',
  dropped: 'goals_state_dropped',
}

/** One change to a goal: pause, drop, start again or steer. */
interface Job {
  (): ReturnType<typeof actOnGoal>
}

const RUNNING = new Set(['active', 'waiting_on_owner', 'waiting_outside'])

const stateLabel = (state: string) => t(STATE_LABEL[state] ?? 'goals_state_active')

/** The owner's goals, or one of them when the address names it. */
export function GoalsPage() {
  const id = (useSearch({ strict: false }) as { id?: string }).id
  return <Panes detailLabel={t('goals_title')} detail={id ? <GoalView id={id} /> : <GoalList />} />
}

function GoalList() {
  const list = useQuery({ queryKey: GOALS_KEY, queryFn: fetchGoals, refetchInterval: POLL_MS })
  const goals = sortGoals(list.data?.goals ?? [])
  return (
    <>
      <PaneHead title={t('goals_title')} />
      <div className="hq-inbox-body">
        <div className="a-wrap flex flex-col gap-3">
          {list.isPending && <p role="status" className="a-body-sm a-muted">{t('goals_loading')}</p>}
          {list.isError && <LoadFailed text={t('goals_load_failed')} onRetry={() => void list.refetch()} />}
          {!list.isError && list.data && goals.length === 0 && (
            <div className="a-empty">
              <span className="a-empty-ic">
                <Target className="a-ic" aria-hidden="true" />
              </span>
              <p>{t('goals_empty')}</p>
            </div>
          )}
          {goals.map((g) => (
            <Link key={g.id} to="/goals" search={{ id: g.id }} className="a-card" data-testid="goal-row">
              <b>{g.title}</b>
              <span className="a-muted">{stateLabel(g.state)}</span>
              <Progress goal={g} />
              {g.waiting_on_you.length > 0 && <span className="a-body-sm">{t('goals_waiting')}: {g.waiting_on_you.map((w) => w.title).join(', ')}</span>}
            </Link>
          ))}
        </div>
      </div>
    </>
  )
}

function Progress({ goal }: { goal: GoalSummary }) {
  return (
    <ul className="a-body-sm flex flex-col gap-1">
      {goal.lines.map((l) => (
        <li key={l.line}>
          {t('goals_line', { done: String(l.value), total: String(l.target), text: l.text })}
        </li>
      ))}
    </ul>
  )
}

function GoalView({ id }: { id: string }) {
  const one = useQuery({ queryKey: [...GOALS_KEY, id], queryFn: () => fetchGoal(id), refetchInterval: POLL_MS })
  return (
    <>
      <PaneHead
        title={one.data?.title ?? t('goals_title')}
        back={
          <Link to="/goals" search={{}} className="a-ib sm" aria-label={t('goals_back')}>
            <ArrowLeft className="a-ic sm" aria-hidden="true" />
          </Link>
        }
      />
      <div className="hq-inbox-body">
        <div className="a-wrap flex flex-col gap-4">
          {one.isPending && <p role="status" className="a-body-sm a-muted">{t('goals_loading')}</p>}
          {one.isError && <LoadFailed text={t('goals_load_failed')} onRetry={() => void one.refetch()} />}
          {one.data && <GoalBody goal={one.data} />}
        </div>
      </div>
    </>
  )
}

function GoalBody({ goal }: { goal: Goal }) {
  const qc = useQueryClient()
  const [steer, setSteer] = useState('')
  const [dropping, setDropping] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const run = useMutation({
    mutationFn: (job: Job) => job(),
    onSuccess: () => {
      setFailure(null)
      setDropping(false)
      void qc.invalidateQueries({ queryKey: GOALS_KEY })
    },
    onError: (e) => setFailure(t('goals_failed', { reason: (e as { message?: string } | null)?.message ?? '' })),
  })
  const running = RUNNING.has(goal.state)
  const over = goal.state === 'met' || goal.state === 'dropped'
  return (
    <>
      <p className="a-muted">{stateLabel(goal.state)}{goal.pause_reason ? `: ${goal.pause_reason}` : ''}</p>
      {goal.why && <p className="a-body-sm">{goal.why}</p>}
      <Progress goal={goal} />
      {goal.state === 'draft' && <p className="a-body-sm">{t('goals_setup_hint', { id: goal.id })}</p>}

      {goal.waiting_on_you.length > 0 && (
        <Link to="/inbox" className="a-card">
          <b>{t('goals_waiting')}</b>
          {goal.waiting_on_you.map((w) => (
            <span key={w.ask_id}>{w.title}</span>
          ))}
        </Link>
      )}

      {failure && <p role="alert" className="a-cap a-muted">{failure}</p>}
      <div className="flex flex-wrap items-center gap-2">
        {running && (
          <button type="button" className="a-btn compact" disabled={run.isPending} onClick={() => run.mutate(() => actOnGoal(goal.id, 'pause'))}>
            {t('goals_pause')}
          </button>
        )}
        {(goal.state === 'paused' || goal.state === 'met') && (
          <button type="button" className="a-btn compact" disabled={run.isPending} onClick={() => run.mutate(() => actOnGoal(goal.id, 'resume'))}>
            {t('goals_resume')}
          </button>
        )}
        {goal.state !== 'dropped' && !dropping && (
          <button type="button" className="a-btn secondary compact" onClick={() => setDropping(true)}>
            {t('goals_drop')}
          </button>
        )}
        {dropping && (
          <>
            <span className="a-body-sm">{t('goals_drop_sure')}</span>
            <button type="button" className="a-btn compact" disabled={run.isPending} onClick={() => run.mutate(() => actOnGoal(goal.id, 'drop'))}>
              {t('goals_drop_yes')}
            </button>
            <button type="button" className="a-btn secondary compact" onClick={() => setDropping(false)}>
              {t('goals_drop_no')}
            </button>
          </>
        )}
      </div>

      {running && (
        <form
          className="flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            const text = steer.trim()
            if (text) run.mutate(() => steerGoal(goal.id, text), { onSuccess: () => setSteer('') })
          }}
        >
          <input className="a-input flex-1" value={steer} maxLength={300} onChange={(e) => setSteer(e.target.value)} aria-label={t('goals_steer')} placeholder={t('goals_steer_hint')} />
          <button type="submit" className="a-btn compact" disabled={run.isPending || !steer.trim()}>
            {t('goals_steer')}
          </button>
        </form>
      )}

      <Section title={t('goals_steps')} empty={goal.tasks.length === 0}>
        {goal.tasks.map((s) => (
          <Link key={s.task} to="/tasks/$id" params={{ id: s.task }} className="a-card">
            <b>{s.title}</b>
            <span className="a-cap a-muted">
              {s.task} · {s.passed_check ? t('goals_step_checked') : s.status.replaceAll('_', ' ')}
              {s.held_by ? ` · ${s.held_by}` : ''}
            </span>
          </Link>
        ))}
      </Section>

      <Section title={t('goals_board')} empty={goal.board.length === 0}>
        {goal.board.map((p) => (
          <div key={p.id} className="a-card">
            <span className="a-cap a-muted">{p.author} · {p.kind.replaceAll('_', ' ')}{p.task ? ` · ${p.task}` : ''}</span>
            <span className="a-body-sm">{p.body}</span>
            {p.source && <span className="a-cap a-muted break-all">{p.source}</span>}
          </div>
        ))}
      </Section>

      <Section title={t('goals_history')} empty={goal.history.length === 0}>
        <ul className="a-body-sm flex flex-col gap-1">
          {goal.history.map((h, i) => (
            <li key={`${h.at}-${i}`}>{h.text}</li>
          ))}
        </ul>
      </Section>

      {!over && (
        <details>
          <summary className="a-label">{t('goals_outside')}</summary>
          <pre className="a-cap whitespace-pre-wrap">{goal.outside_agent_instruction}</pre>
          <button
            type="button"
            className="a-btn secondary compact"
            onClick={() => void navigator.clipboard.writeText(goal.outside_agent_instruction).then(() => toastNotice(t('goals_copied')))}
          >
            {t('goals_copy')}
          </button>
        </details>
      )}

      <details>
        <summary className="a-label">{t('goals_watch')}</summary>
        <ul className="a-body-sm flex flex-col gap-1">
          <li>{t('goals_watch_repeats', { n: String(goal.watch.repeats_filed) })}</li>
          <li>{t('goals_watch_false', { n: String(goal.watch.lines_later_false) })}</li>
          <li>{t('goals_watch_posts', { n: String(goal.watch.posts_per_finished_task ?? 0) })}</li>
          <li>{t('goals_watch_allowance', { n: String(goal.watch.helper_allowance_used_pct) })}</li>
          <li>{t('goals_watch_cards', { n: String(goal.watch.cards_waiting) })}</li>
          <li>{t('goals_watch_extra', { n: String(goal.watch.set_aside_as_extra) })}</li>
        </ul>
      </details>
    </>
  )
}

function Section({ title, empty, children }: { title: string; empty: boolean; children: React.ReactNode }) {
  if (empty) return null
  return (
    <section aria-label={title} className="flex flex-col gap-2">
      <h3 className="a-label">{title}</h3>
      {children}
    </section>
  )
}
