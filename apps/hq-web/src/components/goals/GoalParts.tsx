import { Link } from '@tanstack/react-router'
import type { Goal, GoalLine, GoalTaskRow } from '~/lib/goalsApi'
import { t, tn, type StringKey } from '~/strings'

function stepState(step: GoalTaskRow, busy: Set<string>): StringKey {
  if (step.passed_check || step.status === 'complete') return 'goals_step_done'
  if (busy.has(step.title)) return 'goals_step_working'
  if (step.status === 'ready_for_review') return 'goals_step_checking'
  if (step.status === 'blocked') return 'goals_step_stuck'
  return step.status === 'in_progress' ? 'goals_step_nobody' : 'goals_step_waiting'
}

function partState(line: GoalLine, steps: GoalTaskRow[]): string {
  if (line.passed) return t('goals_part_done')
  if (line.target > 1) return t('goals_part_count', { done: String(line.value), total: String(line.target) })
  const left = steps.filter((s) => !s.passed_check && s.status !== 'complete').length
  return left === 0 ? t('goals_part_no_steps') : tn('goals_part_steps_left', left)
}

/** How far along a goal is: one bar, then a row for each done line that opens onto its steps. */
export function GoalBar({ lines }: { lines: GoalLine[] }) {
  const done = lines.filter((l) => l.passed).length
  // A goal with one counted line fills as the count does.
  const [one] = lines
  const share = lines.length === 1 && one ? one.value / Math.max(1, one.target) : done / Math.max(1, lines.length)
  return (
    <div className="a-prog">
      <u style={{ width: `${Math.round(share * 100)}%` }} />
    </div>
  )
}

export function GoalParts({ goal }: { goal: Goal }) {
  const busy = new Set(goal.now.working.map((h) => h.step))
  const done = goal.lines.filter((l) => l.passed).length
  return (
    <section className="flex flex-col gap-2" aria-label={t('goals_progress')}>
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="a-label">{t('goals_progress')}</h3>
        <span className="a-body-sm">{t('goals_parts_done', { done: String(done), total: String(goal.lines.length) })}</span>
      </div>
      <GoalBar lines={goal.lines} />
      {goal.lines.map((line) => {
        const steps = goal.tasks.filter((s) => s.line === line.line)
        return (
          <details key={line.line} className="a-card group" data-testid="goal-part">
            <summary className="flex cursor-pointer gap-3" style={{ listStyle: 'none' }}>
              <span className={line.passed ? 'a-ok-t' : 'a-muted'} aria-hidden="true">
                {line.passed ? '✓' : '○'}
              </span>
              <span className="flex min-w-0 flex-col gap-1">
                <span className="a-body-sm line-clamp-2 group-open:line-clamp-none">{line.text}</span>
                <span className={`a-cap ${line.passed ? 'a-ok-t' : 'a-muted'}`}>{partState(line, steps)} ⌄</span>
              </span>
            </summary>
            {!line.passed && line.detail && <span className="a-cap a-muted">{line.detail}</span>}
            <div className="flex flex-col gap-2 pt-2">
              {steps.map((s) => (
                <Link key={s.task} to="/tasks/$id" params={{ id: s.task }} className="flex min-h-12 flex-col justify-center gap-1 border-t border-[var(--hairline)] pt-2">
                  <span className="a-body-sm">{s.title}</span>
                  <span className="a-cap a-muted">{t(stepState(s, busy))}</span>
                </Link>
              ))}
            </div>
          </details>
        )
      })}
    </section>
  )
}
