import { ChevronRight } from 'lucide-react'
import { whoName, type Access, type Lockbox, type LockboxCaller, type LockboxPermission } from '~/lib/lockboxApi'
import { countFor, others, whoKey } from '~/lib/lockboxLevels'
import { t, tn, type StringKey } from '~/strings'
import { AgentMark } from './LockboxMarks'

/** Everybody who can work through HQ, and how many tools each may use. */
export function LockboxAgents({ box, nowMs, onAgent }: { box: Lockbox; nowMs: number; onAgent: (caller: LockboxCaller) => void }) {
  return (
    <>
      <p className="a-body-sm a-muted">{t('lockbox_agents_intro')}</p>
      <div className="a-set">
        <div className="a-li">
          <AgentMark name={t('note_who_hq')} kind="hq" />
          <div className="a-li-main">
            <b>{t('note_who_hq')}</b>
            <span>{t('lockbox_hq_all')}</span>
          </div>
        </div>
        {(box.callers ?? []).map((c) => {
          const n = countFor(box, c, nowMs)
          return (
            <button key={whoKey(c.who)} type="button" className="a-li" data-testid="lockbox-agent" onClick={() => onAgent(c)}>
              <AgentMark name={c.name} kind={c.kind} />
              <span className="a-li-main">
                <b>{c.name}</b>
                <span>{n === 0 ? t('lockbox_agent_none') : tn('lockbox_agent_tools', n)}</span>
              </span>
              <ChevronRight className="a-ic a-muted" aria-hidden="true" />
            </button>
          )
        })}
      </div>
    </>
  )
}

const MAY: Record<Access, StringKey> = { off: 'lockbox_may_off', read: 'lockbox_may_read', change: 'lockbox_may_change', act: 'lockbox_may_act' }

/** What a card once gave a device, one kind of helper or an app that is gone. It holds until it is taken back. */
export function LockboxOthers({ box, off, onDisallow }: { box: Lockbox; off: boolean; onDisallow: (p: LockboxPermission) => void }) {
  const rest = others(box)
  if (rest.length === 0) return null
  const labelOf = (name: string) => box.items.find((i) => i.name === name)?.label ?? name
  return (
    <section aria-labelledby="lockbox-others">
      <h3 id="lockbox-others" className="a-grp">{t('lockbox_others')}</h3>
      <div className="a-set">
        {rest.map((p) => (
          <div key={`${whoKey(p.who)} ${p.item}`} className="a-li" data-testid="lockbox-permission">
            <div className="a-li-main">
              <b>{whoName(p.who)}</b>
              <span>{t(MAY[p.access], { name: labelOf(p.item) })}</span>
            </div>
            <button type="button" className="a-btn quiet danger" disabled={off} onClick={() => onDisallow(p)}>{t('grants_revoke')}</button>
          </div>
        ))}
      </div>
    </section>
  )
}
