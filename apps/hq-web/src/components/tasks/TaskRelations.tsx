import { useMemo, useState } from 'react'
import { Plus, X } from 'lucide-react'
import { STATUS_LABELS, type TaskItem } from '~/lib/tasksApi'
import { t } from '~/strings'
import './leaf.css'

interface Props {
  task: TaskItem
  allTasks: TaskItem[]
  busy: boolean
  onUpdate: (id: string, patch: Record<string, unknown>) => Promise<unknown>
  onSelectTask: (id: string) => void
  /** Answers false when HQ did not add it. */
  onCreateSubtask: (parent: TaskItem, title: string) => Promise<unknown>
}

const SECTION_TITLE_CLASS = 'a-label mb-2'
const INPUT_CLASS =
  'a-input flex-1'

function TaskLine({ task, onOpen, children }: { task: TaskItem; onOpen: () => void; children?: React.ReactNode }) {
  return (
    <div className="a-drow l-tall">
      {children}
      <button type="button" onClick={onOpen} className="l-grow l-plain">
        <b className={`a-body-sm-b block l-break ${task.status === 'complete' ? 'l-line' : ''}`}>{task.title}</b>
        <small className="a-cap a-muted block">{task.display_id}</small>
      </button>
      <span className="a-kind sm">{STATUS_LABELS[task.status]}</span>
    </div>
  )
}

export function TaskRelations({ task, allTasks, busy, onUpdate, onSelectTask, onCreateSubtask }: Props) {
  const [subtaskTitle, setSubtaskTitle] = useState('')
  const [dependencyQuery, setDependencyQuery] = useState('')
  const [adding, setAdding] = useState(false)

  const byId = useMemo(() => new Map(allTasks.map((other) => [other.id, other])), [allTasks])
  const subtasks = useMemo(
    () => allTasks.filter((t) => t.parent_task_id === task.id).sort((a, b) => a.display_id.localeCompare(b.display_id)),
    [allTasks, task.id]
  )
  const waitingOn = task.depends_on.map((id) => byId.get(id)).filter((t): t is TaskItem => Boolean(t))
  const blocking = useMemo(() => allTasks.filter((t) => t.depends_on.includes(task.id)), [allTasks, task.id])
  const candidates = allTasks.filter((t) => t.id !== task.id && !task.depends_on.includes(t.id))

  const addSubtask = async () => {
    const title = subtaskTitle.trim()
    // Enter twice while the first is on its way must not add it twice.
    if (!title || adding) return
    setAdding(true)
    if ((await onCreateSubtask(task, title)) !== false) setSubtaskTitle('')
    setAdding(false)
  }

  const addDependency = async () => {
    const displayId = dependencyQuery.trim().split(/\s+/)[0]?.toUpperCase()
    const match = candidates.find((t) => t.display_id.toUpperCase() === displayId)
    if (!match) return
    if ((await onUpdate(task.id, { add_depends_on: [match.id] })) !== false) setDependencyQuery('')
  }

  return (
    <>
      {!task.parent_task_id && (
        <div>
          <h3 className={SECTION_TITLE_CLASS}>
            {t('task_rel_subtasks', { done: task.subtask_done, total: task.subtask_count })}
          </h3>
          {subtasks.length > 0 && (
            <div className="a-card l-lines mb-2">
              {subtasks.map((sub) => {
                const done = sub.status === 'complete'
                return (
                  <TaskLine key={sub.id} task={sub} onOpen={() => onSelectTask(sub.id)}>
                    <button
                      type="button"
                      disabled={busy}
                      title={done ? t('task_reopen') : t('task_mark_complete')}
                      onClick={() => onUpdate(sub.id, { status: done ? 'to_do' : 'complete', expected_status: sub.status })}
                      role="checkbox"
                      aria-checked={done}
                      className="a-chk"
                    >
                      <u />
                    </button>
                  </TaskLine>
                )
              })}
            </div>
          )}
          <div className="flex items-center gap-2">
            <input
              value={subtaskTitle}
              onChange={(e) => setSubtaskTitle(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && addSubtask()}
              placeholder={t('task_rel_add_sub')}
              className={INPUT_CLASS}
            />
            <button type="button" onClick={addSubtask} disabled={busy || !subtaskTitle.trim()} className="a-ib sm" aria-label={t('task_rel_add_sub')}>
              <Plus className="a-ic sm" aria-hidden="true" />
            </button>
          </div>
        </div>
      )}

      <div>
        <h3 className={SECTION_TITLE_CLASS}>{t('task_rel_waiting_on', { n: waitingOn.length })}</h3>
        {waitingOn.length > 0 && (
          <div className="a-card l-lines mb-2">
            {waitingOn.map((dep) => (
              <TaskLine key={dep.id} task={dep} onOpen={() => onSelectTask(dep.id)}>
                <button
                  type="button"
                  disabled={busy}
                  title={t('task_rel_remove_dep')}
                  onClick={() => onUpdate(task.id, { remove_depends_on: [dep.id] })}
                  aria-label={t('task_rel_remove_dep')}
                  className="a-ib sm"
                >
                  <X className="a-ic sm" aria-hidden="true" />
                </button>
              </TaskLine>
            ))}
          </div>
        )}
        <div className="flex items-center gap-2">
          <input
            list={`dependency-candidates-${task.id}`}
            value={dependencyQuery}
            onChange={(e) => setDependencyQuery(e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && addDependency()}
            placeholder={t('task_rel_id_hint')}
            className={INPUT_CLASS}
          />
          <datalist id={`dependency-candidates-${task.id}`}>
            {candidates.map((t) => (
              <option key={t.id} value={`${t.display_id} ${t.title}`} />
            ))}
          </datalist>
          <button type="button" onClick={addDependency} disabled={busy || !dependencyQuery.trim()} className="a-ib sm" aria-label={t('task_rel_id_hint')}>
            <Plus className="a-ic sm" aria-hidden="true" />
          </button>
        </div>
      </div>

      {blocking.length > 0 && (
        <div>
          <h3 className={SECTION_TITLE_CLASS}>{t('task_rel_blocking', { n: blocking.length })}</h3>
          <div className="a-card l-lines">
            {blocking.map((other) => (
              <TaskLine key={other.id} task={other} onOpen={() => onSelectTask(other.id)} />
            ))}
          </div>
        </div>
      )}
    </>
  )
}
