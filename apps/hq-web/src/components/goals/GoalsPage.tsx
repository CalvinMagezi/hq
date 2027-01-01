import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useSearch } from '@tanstack/react-router'
import { ArrowLeft, Target } from 'lucide-react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { GOALS_KEY, actOnGoal, fetchGoal, fetchGoals, keepGoing, sortGoals, steerGoal, type Goal, type GoalPostRow } from '~/lib/goalsApi'
import { relTime } from '~/lib/time'
import { toastNotice } from '~/lib/toast'
import { t } from '~/strings'
import { GoalNow, dotClass, shortState } from './GoalNow'
import { GoalBar, GoalParts } from './GoalParts'

const POLL_MS = 20_000

/** One change to a goal: pause, drop, start again or steer. */
interface Job {
  (): ReturnType<typeof actOnGoal>
}

const RUNNING = new Set(['active', 'waiting_on_owner', 'waiting_outside'])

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
              <b className="line-clamp-3">{g.title}</b>
              <span className="a-body-sm flex items-center gap-2">
                <i className={dotClass(g.now.kind)} />
                {shortState(g.now.kind)}
              </span>
              <GoalBar lines={g.lines} />
              <span className="a-cap a-muted">{t('goals_parts_done', { done: String(g.lines.filter((l) => l.passed).length), total: String(g.lines.length) })}</span>
            </Link>
          ))}
        </div>
      </div>
    </>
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

function Report({ post }: { post: GoalPostRow }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="a-body-sm">{post.body}</span>
      {post.source && <span className="a-cap a-muted break-all">{post.source}</span>}
    </div>
  )
}

function GoalBody({ goal }: { goal: Goal }) {
  const qc = useQueryClient()
  const [tell, setTell] = useState('')
  const [dropping, setDropping] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const run = useMutation({
    mutationFn: (job: Job) => job(),
    onSuccess: () => {
      setFailure(null)
      setDropping(false)
    },
    onError: (e) => setFailure(t('goals_failed', { reason: (e as { message?: string } | null)?.message ?? '' })),
    // Also after a failure: the first half of "keep going" may have gone through.
    onSettled: () => void qc.invalidateQueries({ queryKey: GOALS_KEY }),
  })
  const running = RUNNING.has(goal.state)
  const over = goal.state === 'met' || goal.state === 'dropped'
  const latest = goal.board[goal.board.length - 1]
  const { next } = goal.now
  return (
    <>
      <GoalNow
        goal={goal}
        busy={run.isPending}
        onKeepGoing={() => run.mutate(() => keepGoing(goal.id))}
        onResume={() => run.mutate(() => actOnGoal(goal.id, 'resume'))}
      />
      {failure && <p role="alert" className="a-cap a-muted">{failure}</p>}

      <GoalParts goal={goal} />

      {next && (
        <section className="a-card">
          <h3 className="a-label">{t('goals_next')}</h3>
          <span className="a-body-sm">{next}</span>
        </section>
      )}

      {latest && (
        <details className="a-card group">
          <summary className="flex cursor-pointer flex-col gap-2" style={{ listStyle: 'none' }}>
            <span className="a-label">{t('goals_report')}</span>
            <span className="a-body-sm line-clamp-3 group-open:hidden">
              {latest.body}
            </span>
            <span className="a-cap a-muted group-open:hidden">{t('goals_report_all')} ⌄</span>
          </summary>
          {[...goal.board].reverse().map((p) => (
            <Report key={p.id} post={p} />
          ))}
        </details>
      )}

      {running && (
        <form
          className="flex flex-wrap items-center gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            const text = tell.trim()
            if (text) run.mutate(() => steerGoal(goal.id, text), { onSuccess: () => setTell('') })
          }}
        >
          <input className="a-input flex-1" value={tell} maxLength={300} onChange={(e) => setTell(e.target.value)} aria-label={t('goals_tell_hint')} placeholder={t('goals_tell_hint')} />
          <button type="submit" className="a-btn compact" disabled={run.isPending || !tell.trim()}>
            {t('goals_tell')}
          </button>
        </form>
      )}

      <div className="flex flex-wrap items-center gap-2">
        {running && (
          <button type="button" className="a-btn secondary compact" disabled={run.isPending} onClick={() => run.mutate(() => actOnGoal(goal.id, 'pause'))}>
            {t('goals_pause')}
          </button>
        )}
        {goal.state === 'met' && (
          <button type="button" className="a-btn secondary compact" disabled={run.isPending} onClick={() => run.mutate(() => actOnGoal(goal.id, 'resume'))}>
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

      <details>
        <summary className="a-label flex min-h-12 cursor-pointer items-center">{t('goals_more')}</summary>
        <div className="flex flex-col gap-4">
          <p className="a-body-sm">{goal.title}</p>
          {goal.why && <p className="a-body-sm a-muted">{goal.why}</p>}
          <Section title={t('goals_history')} empty={goal.history.length === 0}>
            <ul className="a-body-sm flex flex-col gap-2">
              {goal.history.map((h, i) => (
                <li key={`${h.at}-${i}`} className="flex flex-col">
                  <span>{h.text}</span>
                  <span className="a-cap a-muted">{relTime(h.at * 1000)}</span>
                </li>
              ))}
            </ul>
          </Section>
          {!over && (
            <Section title={t('goals_outside')} empty={false}>
              <pre className="a-cap whitespace-pre-wrap">{goal.outside_agent_instruction}</pre>
              <button
                type="button"
                className="a-btn secondary compact"
                onClick={() => void navigator.clipboard.writeText(goal.outside_agent_instruction).then(() => toastNotice(t('goals_copied')))}
              >
                {t('goals_copy')}
              </button>
            </Section>
          )}
          <Section title={t('goals_watch')} empty={false}>
            <ul className="a-body-sm flex flex-col gap-1">
              <li>{t('goals_watch_repeats', { n: String(goal.watch.repeats_filed) })}</li>
              <li>{t('goals_watch_false', { n: String(goal.watch.lines_later_false) })}</li>
              <li>{t('goals_watch_posts', { n: String(goal.watch.posts_per_finished_task ?? 0) })}</li>
              <li>{t('goals_watch_allowance', { n: String(goal.watch.helper_allowance_used_pct) })}</li>
              <li>{t('goals_watch_cards', { n: String(goal.watch.cards_waiting) })}</li>
              <li>{t('goals_watch_extra', { n: String(goal.watch.set_aside_as_extra) })}</li>
            </ul>
          </Section>
        </div>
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
