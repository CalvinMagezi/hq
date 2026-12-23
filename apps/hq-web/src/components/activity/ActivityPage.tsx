import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RefreshCw } from 'lucide-react'
import { useState } from 'react'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { disconnect, fetchActivity, fetchReach, setKeyPaused, type When } from '~/lib/agentActivityApi'
import { toastNotice } from '~/lib/toast'
import { t } from '~/strings'
import { DoneView, ReachView } from './ActivityViews'

const POLL_MS = 30_000

type Tab = 'done' | 'reach'

interface Change {
  id: string
  run(): Promise<unknown>
}

const why = (e: unknown) => (e as { message?: string } | null)?.message ?? ''

export interface ActivitySearch {
  when?: When
  who?: string
  tab?: Tab
}

/** The Activity page: what helpers and connections did, and what can reach HQ. The choices live in the address, so Back works. */
export function ActivityPage({ search, onSearch }: { search: ActivitySearch; onSearch: (next: ActivitySearch) => void }) {
  const tab: Tab = search.tab ?? 'done'
  const when: When = search.when ?? 'today'
  const who = search.who ?? null
  const [busy, setBusy] = useState<string | null>(null)
  const qc = useQueryClient()
  const activity = useQuery({
    queryKey: ['agent-activity', when, who],
    queryFn: () => fetchActivity(when, who),
    enabled: tab === 'done',
    // Only today still moves.
    refetchInterval: when === 'today' ? POLL_MS : false,
  })
  const reach = useQuery({ queryKey: ['agent-reach'], queryFn: fetchReach, enabled: tab === 'reach' })
  const change = useMutation({
    mutationFn: async ({ id, run }: Change) => {
      setBusy(id)
      await run()
    },
    onError: (e) => toastNotice(t('act_change_failed', { reason: why(e) })),
    onSettled: async () => {
      await qc.invalidateQueries({ queryKey: ['agent-reach'] })
      setBusy(null)
    },
  })
  const shown = tab === 'done' ? activity : reach
  const nowMs = Date.now()

  return (
    <Panes
      detailLabel={t('act_title')}
      detail={
        <>
          <PaneHead title={t('act_title')}>
            <button type="button" className="a-btn quiet compact" onClick={() => void shown.refetch()} aria-label={t('act_refresh')}>
              <RefreshCw className="a-ic sm" aria-hidden="true" />
            </button>
          </PaneHead>
          <div className="a-tabs" role="tablist" aria-label={t('act_title')}>
            {(['done', 'reach'] as const).map((id) => (
              <button key={id} type="button" role="tab" className="a-tab" aria-selected={tab === id} onClick={() => onSearch({ ...search, tab: id === 'done' ? undefined : id })}>
                {t(id === 'done' ? 'act_tab_done' : 'act_tab_reach')}
              </button>
            ))}
          </div>
          <div className="hq-inbox-body">
            <div className="a-wrap flex flex-col gap-4">
              {shown.isError && (
                <p role="alert" className="a-body-sm a-warn-t">
                  {t('act_load_failed', { reason: why(shown.error) })}{' '}
                  <button type="button" className="a-link" onClick={() => void shown.refetch()}>
                    {t('act_retry')}
                  </button>
                </p>
              )}
              {tab === 'done' ? (
                <DoneView
                  when={when}
                  onWhen={(next) => onSearch({ ...search, when: next === 'today' ? undefined : next })}
                  who={who}
                  onWho={(id) => onSearch({ ...search, who: id ?? undefined })}
                  data={activity.data}
                  nowMs={nowMs}
                />
              ) : (
                reach.data && (
                  <ReachView
                    reach={reach.data}
                    nowMs={nowMs}
                    busy={busy}
                    onPause={(k) => change.mutate({ id: k.id, run: () => setKeyPaused(k.id, !k.paused) })}
                    onDisconnect={(c) => change.mutate({ id: c.id, run: () => disconnect(c.id) })}
                  />
                )
              )}
            </div>
          </div>
        </>
      }
    />
  )
}
