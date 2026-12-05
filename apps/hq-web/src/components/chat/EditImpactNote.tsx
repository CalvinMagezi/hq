import { AlertTriangle } from 'lucide-react'
import { t } from '~/strings'
import { dropLine } from '~/lib/topicEdit'
import type { PendingDrop } from './useEditGuard'

/** The warning before an edit that would also remove messages kept in topics: go ahead, or leave it. */
export function EditImpactNote({ drop, onCancel }: { drop: PendingDrop; onCancel: () => void }) {
  return (
    <div className="a-stale" role="alert" data-testid="edit-impact">
      <AlertTriangle className="a-ic sm" aria-hidden="true" />
      <span>{dropLine(drop.impact)}</span>
      <button type="button" className="a-btn quiet compact" onClick={onCancel}>
        {t('topic_edit_drop_keep')}
      </button>
      <button type="button" className="a-btn danger compact" onClick={drop.go}>
        {t('topic_edit_drop_go')}
      </button>
    </div>
  )
}
