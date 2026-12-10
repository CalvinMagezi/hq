import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { fetchSavedFor, forgetMemory, type SavedMemory } from '~/lib/memoryApi'
import { t } from '~/strings'

/** A reply this old is not asked about: the line is for what HQ just saved, and an old chat should not make a request per reply. */
export const SAVED_LINE_DAYS = 3
/** HQ writes a memory just after the reply shows, so the line asks again for this long. */
export const SAVED_WATCH_MS = 60_000

export const savedLineWanted = (at: number, now = Date.now()): boolean => SAVED_LINE_DAYS * 86_400_000 > now - at

/**
 * "HQ saved: <what>. Forget", under a reply HQ learned something from on its own. One quiet line
 * per memory, no push. Memories the owner asked for ("remember that ...") are not listed; they
 * already show as a step. Forget deletes the memory for good and HQ will not save it again.
 */
export function SavedMemories({ turn, at }: { turn: string; at: number }) {
  const wanted = savedLineWanted(at)
  const fresh = SAVED_WATCH_MS > Date.now() - at
  const found = useQuery({
    queryKey: ['memory-saved', turn],
    queryFn: () => fetchSavedFor(turn),
    enabled: wanted,
    retry: false,
    staleTime: 30_000,
    // Still inside the first minute: look again until something shows up.
    refetchInterval: (q) => (fresh && (q.state.data?.saved.length ?? 0) === 0 ? 5_000 : false),
  })
  const saved = found.data?.saved ?? []
  if (!wanted || saved.length === 0) return null
  return (
    <div data-testid="saved-memories">
      {saved.map((m) => (
        <SavedLine key={m.id} memory={m} />
      ))}
    </div>
  )
}

function SavedLine({ memory }: { memory: SavedMemory }) {
  const qc = useQueryClient()
  const [said, setSaid] = useState<string | null>(null)
  const forget = useMutation({
    mutationFn: () => forgetMemory(memory.id),
    onSuccess: () => {
      setSaid(t('chat_saved_forgotten'))
      void qc.invalidateQueries({ queryKey: ['memory'] })
    },
    onError: () => setSaid(t('chat_saved_failed')),
  })
  return (
    <p className="a-cap a-muted hq-changed" data-testid="saved-memory">
      <span>{said ?? t('chat_saved', { text: memory.summary })}</span>
      {said === null && (
        <button type="button" className="a-btn quiet hq-meta-gap" disabled={forget.isPending} onClick={() => forget.mutate()} aria-label={t('chat_saved_forget_label')}>
          {t('chat_saved_forget')}
        </button>
      )}
    </p>
  )
}
