import { ChevronDown, Loader2 } from 'lucide-react'
import './tasks.css'
import { STATUS_LABELS, STATUS_ORDER, type TaskPriority, type TaskStatus } from '~/lib/tasksApi'
import { t } from '~/strings'
import { PRIORITIES } from './taskFields'
import { Menu } from '~/components/ui/Menu'

interface Props {
  /** Tasks on screen, and how many of them are ticked. */
  total: number
  ticked: number
  /** An action is running: how many requests have settled so far. */
  progress: { settled: number; total: number } | null
  /** What the last action did. Cleared when the selection changes. */
  message: string | null
  onSelectAll: () => void
  onClear: () => void
  onDone: () => void
  onStatus: (status: TaskStatus) => void
  onPriority: (priority: TaskPriority | null) => void
  /** Archives the ticked tasks, or brings them back when the list is the archive. */
  archiveLabel: 'Archive' | 'Unarchive'
  onArchive: () => void
}

/** The bar that takes the place of the tabs while tasks are being picked. */
export function BulkActionBar({ total, ticked, progress, message, onSelectAll, onClear, onDone, onStatus, onPriority, archiveLabel, onArchive }: Props) {
  const running = progress !== null
  const none = ticked === 0
  const allTicked = total > 0 && ticked === total

  return (
    <div role="toolbar" aria-label={t('tasks_bulk_bar')} className="tk-bulk">
      <b aria-live="polite">
        {running ? (
          <span className="tk-meta">
            <Loader2 className="a-ic sm" aria-hidden="true" />
            {t('tasks_bulk_progress', { settled: progress.settled, total: progress.total })}
          </span>
        ) : (
          t('tasks_bulk_selected', { n: ticked })
        )}
      </b>
      <button type="button" disabled={running || total === 0} onClick={allTicked ? onClear : onSelectAll} className="a-btn compact quiet">
        {allTicked ? t('inbox_clear') : t('tasks_bulk_select_all', { n: total })}
      </button>
      <PickMenu label={t('tasks_bulk_set_status')} disabled={running || none}>
        {STATUS_ORDER.map((status) => (
          <MenuItem key={status} onClick={() => onStatus(status)}>
            {STATUS_LABELS[status]}
          </MenuItem>
        ))}
      </PickMenu>
      <PickMenu label={t('tasks_bulk_set_priority')} disabled={running || none}>
        {PRIORITIES.map((p) => (
          <MenuItem key={p} onClick={() => onPriority(p)}>
            {t(`tasks_priority_${p}`)}
          </MenuItem>
        ))}
        <MenuItem onClick={() => onPriority(null)}>{t('tasks_bulk_no_priority')}</MenuItem>
      </PickMenu>
      <button type="button" disabled={running || none} onClick={onArchive} className="a-btn compact quiet">
        {archiveLabel === 'Archive' ? t('tasks_archive_action') : t('tasks_unarchive_action')}
      </button>
      <button type="button" disabled={running} onClick={onDone} className="a-btn compact">
        {t('safe_done_button')}
      </button>
      {message && !running && (
        <p className="a-snack" role="status">
          <span>{message}</span>
        </p>
      )}
    </div>
  )
}

function PickMenu({ label, disabled, children }: { label: string; disabled: boolean; children: React.ReactNode }) {
  return (
    <Menu
      worded
      label={label}
      disabled={disabled}
      buttonClass="a-btn compact secondary"
      button={
        <>
          {label}
          <ChevronDown className="a-ic xs" aria-hidden="true" />
        </>
      }
    >
      {children}
    </Menu>
  )
}

function MenuItem({ onClick, children }: { onClick: () => void; children: React.ReactNode }) {
  return (
    <button type="button" role="menuitem" onClick={onClick} className="a-menu-item">
      {children}
    </button>
  )
}
