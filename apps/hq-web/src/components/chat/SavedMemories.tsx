import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { answerChange, fetchSavedFor, forgetMemory, type MemoryChange, type SavedMemory } from '~/lib/memoryApi'
import { t } from '~/strings'

/** A reply this old is not asked about: the line is for what HQ just saved, and an old chat should not make a request per reply. */
export const SAVED_LINE_DAYS = 3
/** HQ writes a memory just after the reply shows, so the line asks again for this long. */
export const SAVED_WATCH_MS = 60_000

export const savedLineWanted = (at: number, now = Date.now()): boolean => SAVED_LINE_DAYS * 86_400_000 > now - at

/**
 * "HQ saved: <what>. Forget", under a reply HQ learned something from on its own. One quiet line
 * per memory, no push. Memories the owner asked for ("remember that ...") are not listed; they
 * already show as a step. Forget deletes the memory for good and HQ will not save it again. A new
 * note that may replace an older one, asked for or not, adds a line with Replace and Keep both.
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
    refetchInterval: (q) => (fresh && (q.state.data?.saved.length ?? 0) + (q.state.data?.changed?.length ?? 0) === 0 ? 5_000 : false),
  })
  const [forgotten, setForgotten] = useState<number[]>([])
  const saved = found.data?.saved ?? []
  // A question about a note that was just forgotten has nothing left to ask.
  const changed = (found.data?.changed ?? []).filter((c) => !forgotten.includes(c.new_id))
  if (!wanted || saved.length + changed.length === 0) return null
  return (
    <div data-testid="saved-memories">
      {saved.map((m) => (
        <SavedLine key={m.id} memory={m} onForgotten={() => setForgotten((ids) => [...ids, m.id])} />
      ))}
      {changed.map((c) => (
        <ChangeLine key={`${c.new_id}-${c.old_id}`} change={c} />
      ))}
    </div>
  )
}

export function ChangeLine({ change }: { change: MemoryChange }) {
  const qc = useQueryClient()
  const [said, setSaid] = useState<string | null>(null)
  const answer = useMutation({
    mutationFn: (choice: 'replace' | 'keep') => answerChange(change, choice),
    onSuccess: (_, choice) => {
      setSaid(t(choice === 'replace' ? 'chat_replace_done' : 'chat_replace_kept'))
      void qc.invalidateQueries({ queryKey: ['memory'] })
    },
  })
  return (
    <p className="a-cap a-muted hq-changed" data-testid="memory-change">
      <span>{said ?? t(answer.isError ? 'chat_replace_failed' : 'chat_replace_ask', { new: change.new, old: change.old })}</span>
      {said === null && (
        <>
          <button type="button" className="a-btn quiet hq-meta-gap" disabled={answer.isPending} onClick={() => answer.mutate('replace')}>
            {t('chat_replace_yes')}
          </button>
          <button type="button" className="a-btn quiet hq-meta-gap" disabled={answer.isPending} onClick={() => answer.mutate('keep')}>
            {t('chat_replace_keep')}
          </button>
        </>
      )}
    </p>
  )
}

function SavedLine({ memory, onForgotten }: { memory: SavedMemory; onForgotten: () => void }) {
  const qc = useQueryClient()
  const [said, setSaid] = useState<string | null>(null)
  const forget = useMutation({
    mutationFn: () => forgetMemory(memory.id),
    onSuccess: () => {
      setSaid(t('chat_saved_forgotten'))
      onForgotten()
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
