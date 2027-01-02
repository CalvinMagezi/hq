import { useState } from 'react'
import { ScopeChoices, scopeTitle } from '~/components/ScopeChoices'
import type { Connection } from '~/lib/agentActivityApi'
import { unixToMs, type ConnectorStatus, type GrantScope } from '~/lib/connectorApi'
import { clockTime, relTime } from '~/lib/time'
import { t } from '~/strings'

export interface ConnectionsProps {
  connections: Connection[]
  nowMs: number
  busy: string | null
  /** Absent while it loads, or from an HQ that does not say. */
  connector?: ConnectorStatus
  onDisconnect: (connection: Connection) => void
  onTurnBackOn: (connection: Connection) => void
  onScope: (connection: Connection, scope: GrantScope) => void
  onAllowNew: () => void
  onCloseNew: () => void
}

type Open = { id: string; what: 'disconnect' } | { id: string; what: 'access'; scope: GrantScope }

/** The key the Allow and Close buttons go busy under. */
export const NEW_CONNECTION = 'new-connection'

/** The apps connected to HQ: what each may do, and the way in for one more. */
export function Connections(p: ConnectionsProps) {
  const [open, setOpen] = useState<Open | null>(null)
  const idle = p.busy === null
  const until = p.connector?.armed_until ? unixToMs(p.connector.armed_until) : 0
  const armed = until > p.nowMs
  return (
    <section aria-labelledby="activity-connections" className="flex flex-col gap-2">
      <h3 id="activity-connections" className="a-label">
        {t('act_connections_title')}
      </h3>
      {p.connections.length === 0 ? (
        <p className="a-body-sm a-muted">{t('act_connections_none')}</p>
      ) : (
        <ul className="a-card l-lines">
          {p.connections.map((c) => (
            <li key={c.id} className="l-pad flex flex-wrap items-center gap-3" data-testid="activity-connection">
              <div className="min-w-[12rem] flex-1">
                <b className="block a-body">{c.name}</b>
                <span className="block a-cap a-muted">
                  {[scopeTitle(c.can), c.last_used_at ? t('act_last_used', { when: relTime(c.last_used_at, p.nowMs) }) : t('act_never_used')].join(' · ')}
                </span>
                {c.held && <span className="block a-cap a-warn-t">{t('act_held')}</span>}
                {open?.id === c.id && open.what === 'disconnect' && <span className="block a-cap a-warn-t">{t('act_disconnect_note')}</span>}
              </div>
              {open?.id === c.id && open.what === 'disconnect' ? (
                <span className="flex gap-2">
                  <button type="button" className="a-btn quiet compact" onClick={() => setOpen(null)}>
                    {t('act_keep')}
                  </button>
                  <button type="button" className="a-btn quiet danger compact" disabled={!idle} aria-busy={p.busy === c.id || undefined} onClick={() => p.onDisconnect(c)}>
                    {t('act_disconnect_sure')}
                  </button>
                </span>
              ) : (
                <span className="flex gap-2">
                  {c.held ? (
                    <button type="button" className="a-btn secondary compact" disabled={!idle} aria-busy={p.busy === c.id || undefined} onClick={() => p.onTurnBackOn(c)}>
                      {t('act_turn_back_on')}
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="a-btn secondary compact"
                      disabled={!idle}
                      aria-expanded={open?.id === c.id}
                      onClick={() => setOpen(open?.id === c.id ? null : { id: c.id, what: 'access', scope: c.can })}
                    >
                      {t('act_change_access')}
                    </button>
                  )}
                  <button type="button" className="a-btn quiet danger compact" disabled={!idle} onClick={() => setOpen({ id: c.id, what: 'disconnect' })}>
                    {t('act_disconnect')}
                  </button>
                </span>
              )}
              {open?.id === c.id && open.what === 'access' && (
                <div className="basis-full flex flex-col gap-2" data-testid="activity-access">
                  <ScopeChoices value={open.scope} onPick={(scope) => setOpen({ ...open, scope })} label={t('connect_what_may')} />
                  <p className="a-cap a-muted">{t('act_access_note')}</p>
                  <span className="flex gap-2">
                    <button type="button" className="a-btn quiet compact" onClick={() => setOpen(null)}>
                      {t('act_access_cancel')}
                    </button>
                    <button
                      type="button"
                      className="a-btn compact"
                      disabled={!idle || open.scope === c.can}
                      aria-busy={p.busy === c.id || undefined}
                      onClick={() => {
                        p.onScope(c, open.scope)
                        setOpen(null)
                      }}
                    >
                      {t('act_access_save')}
                    </button>
                  </span>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      {p.connector?.enabled && (
        <div className="flex flex-col gap-2 items-start">
          {armed ? (
            <>
              <p className="a-body-sm">{t('act_connect_open', { time: clockTime(until) })}</p>
              <p className="a-body-sm break-all">
                <code>{p.connector.url}</code>
              </p>
              <p className="a-cap a-muted">{t('act_connect_elsewhere')}</p>
              <button type="button" className="a-btn secondary compact" disabled={!idle} aria-busy={p.busy === NEW_CONNECTION || undefined} onClick={p.onCloseNew}>
                {t('act_connect_close')}
              </button>
            </>
          ) : (
            <button type="button" className="a-btn secondary compact" disabled={!idle} aria-busy={p.busy === NEW_CONNECTION || undefined} onClick={p.onAllowNew}>
              {t('act_connect_allow')}
            </button>
          )}
        </div>
      )}
    </section>
  )
}
