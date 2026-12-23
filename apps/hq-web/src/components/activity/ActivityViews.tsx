import { Link } from '@tanstack/react-router'
import { useState } from 'react'
import type { Activity, AgentKey, Connection, Reach, Thing, When, Working } from '~/lib/agentActivityApi'
import { WHENS } from '~/lib/agentActivityApi'
import { SCOPE_CHOICES, type GrantScope } from '~/lib/connectorApi'
import { displayZone, relTime } from '~/lib/time'
import { t, tn, type StringKey } from '~/strings'
import { chipName, didLines, rowName } from './words'

const WHEN_LABEL: Record<When, StringKey> = { today: 'act_today', yesterday: 'act_yesterday', week: 'act_week' }

/** The clock time, with the day when it was not today. */
function at(when: string, nowMs: number): string {
  const zone = displayZone()
  const day = (ms: number) => new Intl.DateTimeFormat('en-CA', { timeZone: zone }).format(ms)
  const ms = Date.parse(when)
  const today = day(ms) === day(nowMs)
  return new Intl.DateTimeFormat(undefined, { timeZone: zone, hour: '2-digit', minute: '2-digit', ...(today ? {} : { weekday: 'short' }) }).format(ms)
}

function Title({ kind, title, target }: { kind: Thing['kind']; title: string; target: string | null }) {
  if (kind === 'task' && target) {
    return (
      <Link to="/tasks/$id" params={{ id: target }} className="a-link a-body">
        {title}
      </Link>
    )
  }
  if (kind === 'note' && target) {
    return (
      <Link to="/notes/$" params={{ _splat: target }} className="a-link a-body">
        {title}
      </Link>
    )
  }
  return title ? <span className="a-body">{title}</span> : null
}

function ThingRow({ thing, nowMs }: { thing: Thing; nowMs: number }) {
  const lines = didLines(thing)
  const refusedTools = thing.steps.filter((s) => s.failed > 0).map((s) => s.tool.replace(/_/g, ' '))
  return (
    <li className="l-pad flex flex-col gap-0.5" data-testid="activity-thing">
      <Title kind={thing.kind} title={thing.title} target={thing.ref} />
      {lines.length > 0 && <span className="a-body-sm">{lines.join(' · ')}</span>}
      {thing.failed > 0 && (
        <span className="a-body-sm a-warn-t break-words">
          {[tn('act_refused', thing.failed), refusedTools.join(', '), thing.error].filter(Boolean).join(' · ')}
        </span>
      )}
      <span className="a-cap a-muted">
        {rowName(thing)} · {at(thing.last_at, nowMs)}
      </span>
    </li>
  )
}

function WorkingList({ working, nowMs }: { working: Working[]; nowMs: number }) {
  if (working.length === 0) return null
  return (
    <section aria-labelledby="activity-working" className="flex flex-col gap-2">
      <h3 id="activity-working" className="a-label">
        {t('act_working')}
      </h3>
      <ul className="a-card l-lines">
        {working.map((w) => (
          <li key={`${w.task}-${w.since}`} className="l-pad flex flex-col gap-0.5">
            <Title kind="task" title={w.title} target={w.task} />
            {w.line && <span className="a-body-sm break-words">{w.line}</span>}
            <span className="a-cap a-muted">{t('act_working_line', { who: w.name || chipName(w), when: relTime(w.seen_at, nowMs) })}</span>
          </li>
        ))}
      </ul>
    </section>
  )
}

export interface DoneViewProps {
  when: When
  onWhen: (when: When) => void
  who: string | null
  onWho: (id: string | null) => void
  data: Activity | undefined
  nowMs: number
}

/** "What happened": pick the days, pick who, read what they touched. */
export function DoneView({ when, onWhen, who, onWho, data, nowMs }: DoneViewProps) {
  const chosen = data?.who.find((w) => w.id === who)
  // Who holds what is about now, so a past day shows none of it.
  const working = when === 'yesterday' ? [] : (data?.working.filter((w) => who === null || w.who === who) ?? [])
  return (
    <div className="flex flex-col gap-4">
      <div role="group" aria-label={t('act_when_aria')} className="a-chips !px-0">
        {WHENS.map((w) => (
          <button key={w} type="button" className="a-chip" aria-pressed={when === w} onClick={() => onWhen(w)}>
            {t(WHEN_LABEL[w])}
          </button>
        ))}
      </div>
      {data && (who !== null || data.who.length !== 0) && (
        <div role="group" aria-label={t('act_who_aria')} className="a-chips !px-0 !pt-0">
          <button type="button" className="a-chip" aria-pressed={who === null} onClick={() => onWho(null)}>
            {t('act_everyone')}
          </button>
          {data.who.map((w) => (
            <button key={w.id} type="button" className="a-chip" aria-pressed={who === w.id} onClick={() => onWho(who === w.id ? null : w.id)}>
              {chipName(w)}
            </button>
          ))}
        </div>
      )}
      {data && (
        <>
          {chosen && (
            <p className="a-cap a-muted" data-testid="activity-summary">
              {[
                tn('act_changed', chosen.changed),
                tn('act_looked', chosen.opened),
                chosen.searched > 0 && tn('act_searched', chosen.searched),
                chosen.failed > 0 && tn('act_refused', chosen.failed),
              ]
                .filter(Boolean)
                .join(' · ')}
            </p>
          )}
          <WorkingList working={working} nowMs={nowMs} />
          {data.things.length === 0 ? (
            <p className="a-body-sm a-muted">{t('act_empty')}</p>
          ) : (
            <ul className="a-card l-lines">
              {data.things.map((thing) => (
                <ThingRow key={thing.key} thing={thing} nowMs={nowMs} />
              ))}
            </ul>
          )}
          {data.more && <p className="a-cap a-muted">{t('act_more')}</p>}
          <p className="a-cap a-muted">{t('act_footer')}</p>
        </>
      )}
    </div>
  )
}

const scopeTitle = (scope: GrantScope) => {
  const found = SCOPE_CHOICES.find((s) => s.id === scope)
  return found ? t(found.title) : scope
}

const used = (at: string | null, nowMs: number) => (at ? t('act_last_used', { when: relTime(at, nowMs) }) : t('act_never_used'))

export interface ReachViewProps {
  reach: Reach
  nowMs: number
  busy: string | null
  onPause: (key: AgentKey) => void
  onDisconnect: (connection: Connection) => void
}

/** "Who can get in": every key and connection, with the one control each has. */
export function ReachView({ reach, nowMs, busy, onPause, onDisconnect }: ReachViewProps) {
  const [sure, setSure] = useState<string | null>(null)
  return (
    <div className="flex flex-col gap-4">
      <section aria-labelledby="activity-keys" className="flex flex-col gap-2">
        <h3 id="activity-keys" className="a-label">
          {t('act_keys_title')}
        </h3>
        {reach.keys.length === 0 ? (
          <p className="a-body-sm a-muted">{t('act_keys_none')}</p>
        ) : (
          <ul className="a-card l-lines">
            {reach.keys.map((k) => (
              <li key={k.id} className="l-pad flex items-center gap-3" data-testid="activity-key">
                <div className="min-w-0 flex-1">
                  <b className="block a-body">{k.name}</b>
                  <span className="block a-cap a-muted">
                    {[scopeTitle(k.can === 'read' ? 'read_only' : k.can), t('act_key_ends', { hint: k.key_hint }), used(k.last_used_at, nowMs)].join(' · ')}
                  </span>
                  {k.paused && <span className="block a-cap a-warn-t">{t('act_paused')}</span>}
                </div>
                <button type="button" className="a-btn secondary compact" disabled={busy !== null} aria-busy={busy === k.id || undefined} onClick={() => onPause(k)}>
                  {t(k.paused ? 'act_resume' : 'act_pause')}
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      <section aria-labelledby="activity-connections" className="flex flex-col gap-2">
        <h3 id="activity-connections" className="a-label">
          {t('act_connections_title')}
        </h3>
        {reach.connections.length === 0 ? (
          <p className="a-body-sm a-muted">{t('act_connections_none')}</p>
        ) : (
          <ul className="a-card l-lines">
            {reach.connections.map((c) => (
              <li key={c.id} className="l-pad flex flex-wrap items-center gap-3" data-testid="activity-connection">
                <div className="min-w-0 flex-1">
                  <b className="block a-body">{c.name}</b>
                  <span className="block a-cap a-muted">{[scopeTitle(c.can), used(c.last_used_at, nowMs)].join(' · ')}</span>
                  {sure === c.id && <span className="block a-cap a-warn-t">{t('act_disconnect_note')}</span>}
                </div>
                {sure === c.id ? (
                  <span className="flex gap-2">
                    <button type="button" className="a-btn quiet compact" onClick={() => setSure(null)}>
                      {t('act_keep')}
                    </button>
                    <button type="button" className="a-btn quiet danger compact" disabled={busy !== null} aria-busy={busy === c.id || undefined} onClick={() => onDisconnect(c)}>
                      {t('act_disconnect_sure')}
                    </button>
                  </span>
                ) : (
                  <button type="button" className="a-btn quiet danger compact" disabled={busy !== null} onClick={() => setSure(c.id)}>
                    {t('act_disconnect')}
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  )
}
