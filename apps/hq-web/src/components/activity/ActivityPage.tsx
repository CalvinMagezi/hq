import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RefreshCw } from 'lucide-react'
import { useEffect, useState } from 'react'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { disconnect, fetchActivity, fetchReach, setKeyPaused, turnBackOn, type When } from '~/lib/agentActivityApi'
import { toastNotice } from '~/lib/toast'
import { allowNewConnection, closeConnectionWindow, fetchConnectorStatus, setGrantScope } from '~/lib/connectorApi'
import { t } from '~/strings'
import { DoneView, ReachView } from './ActivityViews'
import { NEW_CONNECTION } from './Connections'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { failWords } from '~/lib/failWords'

const POLL_MS = 30_000
const ARMED_POLL_MS = 3_000

type Tab = 'done' | 'reach'

interface Change {
  id: string
  run(): Promise<unknown>
}

const why = (e: unknown) => failWords(e, '')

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
  // Read again while a window is open, so the new connection shows up by itself.
  const connector = useQuery({
    queryKey: ['agent-connector'],
    queryFn: fetchConnectorStatus,
    enabled: tab === 'reach',
    refetchInterval: (q) => (q.state.data?.armed_until ? ARMED_POLL_MS : false),
  })
  const armed = connector.data?.armed_until ?? null
  useEffect(() => {
    void qc.invalidateQueries({ queryKey: ['agent-reach'] })
  }, [armed, qc])
  const change = useMutation({
    mutationFn: async ({ id, run }: Change) => {
      setBusy(id)
      await run()
    },
    onError: (e) => toastNotice(t('act_change_failed', { reason: why(e) })),
    onSettled: async () => {
      await Promise.all([qc.invalidateQueries({ queryKey: ['agent-reach'] }), qc.invalidateQueries({ queryKey: ['agent-connector'] })])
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
                <LoadFailed text={t('act_load_failed', { reason: why(shown.error) })} onRetry={() => void shown.refetch()} />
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
                    connections={{
                      connector: connector.data,
                      onDisconnect: (c) => change.mutate({ id: c.id, run: () => disconnect(c.id) }),
                      onTurnBackOn: (c) => change.mutate({ id: c.id, run: () => turnBackOn(c.id) }),
                      onScope: (c, scope) => change.mutate({ id: c.id, run: () => setGrantScope(c.id, c.can, scope) }),
                      onAllowNew: () => change.mutate({ id: NEW_CONNECTION, run: allowNewConnection }),
                      onCloseNew: () => change.mutate({ id: NEW_CONNECTION, run: closeConnectionWindow }),
                    }}
                  />
                )
              )}
              {shown.isPending && <span role="status" className="a-skel t" aria-label={t('web_loading')} />}
            </div>
          </div>
        </>
      }
    />
  )
}
