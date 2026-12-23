import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, Circle, Loader2 } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { MarkdownViewer } from '~/components/MarkdownViewer'
import { TaskCheckpoint } from '~/components/tasks/TaskCheckpoint'
import { TaskComments } from '~/components/tasks/TaskComments'
import { addCommentClient, fetchRelatedTasksClient, fetchTaskClient, STATUS_LABELS, updateTaskClient, type TaskItem, type TaskStatus } from '~/lib/tasksApi'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { t } from '~/strings'

/** The sub-tasks of `id`, in the order HQ lists them: the task's checklist. */
export function stepsOf(tasks: TaskItem[], id: string): TaskItem[] {
  return tasks.filter((x) => x.parent_task_id === id)
}

/** The task without leaving the page: where it stands, its steps, the last checkpoint, the review answer and comments. */
export function TaskPeek({ id, onClose }: { id: string; onClose: () => void }) {
  const queries = useQueryClient()
  const task = useQuery({ queryKey: ['peek-task', id], queryFn: () => fetchTaskClient(id), retry: false })
  const related = useQuery({ queryKey: ['peek-related', id], queryFn: () => fetchRelatedTasksClient(id), retry: false })
  useRefreshOn(['task:sync'], () => {
    void task.refetch()
    void related.refetch()
  })
  const [note, setNote] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)

  const answer = async (status: TaskStatus) => {
    setBusy(true)
    setFailed(false)
    try {
      // The reason goes first, so whoever picks the task up reads it with the new status.
      if (status !== 'complete' && note.trim()) await addCommentClient(id, note.trim())
      await updateTaskClient(id, { status, expected_status: 'ready_for_review' })
      void queries.invalidateQueries({ queryKey: ['pane-tasks'] })
      onClose()
    } catch {
      setFailed(true)
      void task.refetch()
    } finally {
      setBusy(false)
    }
  }

  const item = task.data
  const steps = item ? stepsOf(related.data ?? [], item.id) : []
  const forReview = item?.status === 'ready_for_review'
  return (
    <Sheet
      title={item?.title ?? t('peek_task')}
      onClose={onClose}
      placement="side"
      className="hq-peek"
      busy={busy}
      footer={
        forReview ? (
          <>
            <button type="button" className="a-btn secondary" disabled={busy} onClick={() => void answer('to_do')}>
              {t('tasks_send_back')}
            </button>
            <button type="button" className="a-btn" disabled={busy} onClick={() => void answer('complete')}>
              {t('peek_approve_review')}
            </button>
          </>
        ) : undefined
      }
    >
      {task.isPending && <Loader2 className="a-ic animate-spin" aria-hidden="true" />}
      {task.isError && (
        <p role="alert" className="a-body-sm a-warn-t">
          {t('peek_unavailable')}
        </p>
      )}
      {item && (
        <>
          <p className="a-body-sm a-muted">{STATUS_LABELS[item.status]}</p>
          {forReview && (
            <div className="a-field">
              <label htmlFor="peek-note" className="a-field-label">
                {t('peek_send_back_why')}
              </label>
              <textarea id="peek-note" rows={2} className="a-input" value={note} onChange={(e) => setNote(e.target.value)} />
            </div>
          )}
          {failed && (
            <p role="alert" className="a-body-sm a-warn-t">
              {t('peek_answer_failed')}
            </p>
          )}
          {item.subtask_count > 0 && (
            <section>
              <p className="a-label">{t('peek_steps', { done: item.subtask_done, total: item.subtask_count })}</p>
              <ul className="hq-peek-steps">
                {steps.map((step) => (
                  <li key={step.id} className="a-body-sm">
                    {step.status === 'complete' ? <Check className="a-ic xs" aria-label={t('tasks_status_complete')} /> : <Circle className="a-ic xs" aria-hidden="true" />}
                    {step.title}
                  </li>
                ))}
              </ul>
            </section>
          )}
          {item.description && <MarkdownViewer content={item.description} />}
          <TaskCheckpoint task={item} />
          <TaskComments taskId={item.id} />
          <Link to="/tasks" search={{ task: item.id }} className="a-btn quiet compact" onClick={onClose}>
            {t('peek_open_tasks')}
          </Link>
        </>
      )}
    </Sheet>
  )
}
