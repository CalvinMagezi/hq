// The state line under the Tasks and Helpers rows in Settings: whether anything waits, at a glance.
import { t } from '~/strings'
import type { TaskCounts } from './tasksApi'
import type { HarnessSession } from './sessionsApi'
import { needsYouCount, workingCount } from './workbench'

/** "12 open · 2 waiting on you". */
export function tasksLine({ open, waiting }: TaskCounts): string {
  if (open === 0) return t('work_tasks_none')
  return waiting > 0 ? t('work_tasks_line', { open, waiting }) : t('work_tasks_line_clear', { open })
}

/** "3 working here · none waiting on you": the same count of working as the header of Helpers. */
export function helpersLine(sessions: HarnessSession[]): string {
  const here = sessions.filter((s) => !s.archived)
  const working = workingCount(here)
  const needs = needsYouCount(here)
  if (working === 0 && needs === 0) return t('work_helpers_none')
  return needs > 0 ? t('work_helpers_line', { working, needs }) : t('work_helpers_line_clear', { working })
}
