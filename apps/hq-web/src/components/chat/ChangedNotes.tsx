import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { fetchTurnUndo, undoTurn, undone, undoLine, type ChangedNotes as Changed } from '~/lib/turnUndo'
import { t, tn } from '~/strings'

/**
 * "HQ changed 3 notes. Undo": one button for everything HQ changed while answering this message.
 * It stays on the reply, so it does not run out the way a notice does. After a press it says what
 * went back, in words, and the button is gone; a note changed since is left as it is.
 */
export function ChangedNotes({ changed }: { changed: Changed }) {
  const qc = useQueryClient()
  const status = useQuery({ queryKey: ['turn-undo', changed.turn], queryFn: () => fetchTurnUndo(changed.turn), retry: false, staleTime: 30_000 })
  const [said, setSaid] = useState<string | null>(null)
  const undo = useMutation({
    mutationFn: () => undoTurn(changed.turn),
    onSuccess: (r) => {
      const n = undone(r)
      const line = undoLine(r)
      // A turn that only changed notes keeps the sentences about notes; anything more speaks of changes.
      const notes = changed.items === 0
      const some = notes ? 'chat_changed_undone_some' : 'chat_changed_undone_some_things'
      setSaid(line === 'none' ? t('chat_changed_nothing') : line === 'all' ? tn(notes ? 'chat_changed_undone' : 'chat_changed_undone_things', n) : t(some, { n: String(n), total: String(n + r.left) }))
      void qc.invalidateQueries()
    },
    onError: () => setSaid(t('chat_changed_failed')),
  })
  const canUndo = said === null && (status.data?.undoable ?? 0) > 0
  return (
    <p className="a-cap a-muted hq-changed" data-testid="changed-notes">
      <span>{said ?? (changed.items === 0 ? tn('chat_changed_notes', changed.count) : tn('chat_changed_things', changed.count + changed.items))}</span>
      {canUndo && (
        <button type="button" className="a-btn quiet hq-meta-gap" disabled={undo.isPending} onClick={() => undo.mutate()} aria-label={t('chat_changed_undo_label')}>
          {t('chat_changed_undo')}
        </button>
      )}
    </p>
  )
}
