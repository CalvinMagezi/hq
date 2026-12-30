import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ArrowLeft, Plus } from 'lucide-react'
import { Panes, PaneHead } from '~/components/ui/Panes'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { fetchTerminals, openTerminal, type TerminalComputer, type TerminalRow } from '~/lib/terminalsApi'
import { folderName, isSame, readableNote, titleOf, type TerminalSearch } from '~/lib/terminalList'
import { failWords } from '~/lib/failWords'
import { t } from '~/strings'
import { TerminalView } from './TerminalView'

const REFRESH_MS = 10_000
/** `native` is the machine HQ itself runs on. */
const nameOf = (host: string) => (host === 'native' ? t('screen_here') : host)

export function TerminalsPage({ search }: { search: TerminalSearch }) {
  const navigate = useNavigate({ from: '/terminals' })
  const queries = useQueryClient()
  const list = useQuery({ queryKey: ['terminals'], queryFn: fetchTerminals, refetchInterval: REFRESH_MS, refetchOnMount: 'always' })
  const chosen = search.host && search.pane ? { host: search.host, pane: search.pane, desk: search.desk === true } : null
  const go = (next: TerminalSearch) => void navigate({ search: next })

  const open = useMutation({
    mutationFn: async (host: string) => ({ host, ...(await openTerminal(host)) }),
    onSuccess: (made) => {
      go({ host: made.host, pane: made.pane, desk: made.desk || undefined })
      void queries.invalidateQueries({ queryKey: ['terminals'] })
    },
  })

  const computers = list.data?.computers ?? []
  const row = chosen ? computers.flatMap((c) => c.terminals).find((r) => isSame(r, chosen)) : undefined

  const computer = (c: TerminalComputer) => (
    <section key={c.host} aria-label={nameOf(c.host)}>
      <div className="hq-terms-computer">
        <h3>{nameOf(c.host)}</h3>
        {c.reachable && (
          <button type="button" className="a-btn compact quiet" disabled={open.isPending} onClick={() => open.mutate(c.host)}>
            <Plus size={16} aria-hidden="true" />
            {open.isPending && open.variables === c.host ? t('terminals_opening') : t('terminals_new')}
          </button>
        )}
      </div>
      {!c.reachable && <p className="hq-terms-note a-body-sm">{readableNote(c.note) ?? t('screen_unreachable', { name: nameOf(c.host) })}</p>}
      {c.reachable && c.terminals.length === 0 && <p className="hq-terms-note a-body-sm">{t('terminals_none')}</p>}
      {open.isError && open.variables === c.host && (
        <p className="hq-terms-note a-body-sm" role="alert">
          {open.error.message}
        </p>
      )}
      {c.terminals.map(item)}
    </section>
  )

  const item = (r: TerminalRow) => {
    const on = chosen !== null && isSame(r, chosen)
    return (
      <button key={`${r.desk ? 'desk' : 'host'}:${r.pane}`} type="button" className={`hq-terms-row${on ? ' is-on' : ''}`} aria-current={on || undefined} onClick={() => go({ host: r.host, pane: r.pane, desk: r.desk || undefined })}>
        <strong>{titleOf(r)}</strong>
        <span className="a-body-sm">{[folderName(r.folder), r.floor, r.tab_name, r.desk ? t('terminals_desk') : t('terminals_background')].filter(Boolean).join(' · ')}</span>
      </button>
    )
  }

  return (
    <Panes
      resizeKey="terminals"
      showDetail={chosen !== null}
      listLabel={t('terminals_title')}
      detailLabel={chosen ? (row ? titleOf(row) : chosen.pane) : t('terminals_title')}
      list={
        <>
          <PaneHead title={t('terminals_title')}>
            <button type="button" className="a-btn quiet compact" onClick={() => void list.refetch()}>
              {t('screen_check_again')}
            </button>
          </PaneHead>
          <div className="hq-terms-list">
            {list.isPending && <p className="hq-terms-note a-body-sm">{t('screen_looking')}</p>}
            {list.isError && <LoadFailed text={t('act_load_failed', { reason: failWords(list.error) })} onRetry={() => void list.refetch()} />}
            {list.data && computers.length === 0 && <p className="hq-terms-note a-body-sm">{t('terminals_no_computer')}</p>}
            {computers.map(computer)}
          </div>
        </>
      }
      detail={
        chosen ? (
          <>
            <PaneHead
              title={row ? `${titleOf(row)} · ${nameOf(chosen.host)}` : nameOf(chosen.host)}
              back={
                <span className="a-back">
                  <button type="button" className="a-btn quiet compact" aria-label={t('terminals_back')} onClick={() => go({})}>
                    <ArrowLeft size={20} aria-hidden="true" />
                  </button>
                </span>
              }
            />
            <TerminalView key={`${chosen.host}:${chosen.desk}:${chosen.pane}`} terminal={chosen} />
          </>
        ) : (
          <p className="a-empty">{t('terminals_pick')}</p>
        )
      }
    />
  )
}
