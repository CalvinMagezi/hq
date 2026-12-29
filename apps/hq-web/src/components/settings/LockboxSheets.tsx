import { useId, useState } from 'react'
import { Check } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { unixToMs } from '~/lib/connectorApi'
import { isGitHub, isGoogle, isKey, isTool, siteName, whoName, type Access, type Lockbox, type LockboxCaller, type LockboxItem, type LockboxUse } from '~/lib/lockboxApi'
import { afterEnd, companyOf, endsAt, levelOf, levelsFor, secondsFor, toolsOf, whoKey, type Lasts, type Shown } from '~/lib/lockboxLevels'
import { dateByAge } from '~/lib/time'
import { t, type StringKey } from '~/strings'
import { AgentMark, LEVEL_ICON, LEVEL_TONE, LEVEL_WORD, LevelChip, ToolMark } from './LockboxMarks'

const USES_SHOWN = 5

const BODY: Record<Access, StringKey> = {
  off: 'lockbox_level_off_body',
  read: 'lockbox_level_read_body',
  change: 'lockbox_level_change_body',
  act: 'lockbox_level_act_body',
}

const LASTS: [Lasts, StringKey][] = [
  ['always', 'lockbox_for_always'],
  ['hour', 'lockbox_for_hour'],
  ['today', 'lockbox_for_today'],
  ['week', 'lockbox_for_week'],
]

/** What a level sheet, a tool's sheet and an app's sheet all need. */
interface Shared {
  box: Lockbox
  off: boolean
  busy: boolean
  error: string | null
  nowMs: number
  onClose: () => void
}

function Trouble({ error }: { error: string | null }) {
  if (!error) return null
  return <p role="alert" className="a-warn-t a-body-sm">{error}</p>
}

/** What used it last, in the words HQ wrote down. */
function Uses({ uses, title, nowMs }: { uses: LockboxUse[]; title: (u: LockboxUse) => string; nowMs: number }) {
  const [all, setAll] = useState(false)
  const more = uses.length - USES_SHOWN
  return (
    <section className="flex flex-col gap-2">
      <h3 className="a-grp lb-grp">{t('lockbox_last_used')}</h3>
      {uses.length === 0 ? (
        <p className="a-muted a-body-sm">{t('lockbox_not_used')}</p>
      ) : (
        <div className="a-set lb-framed">
          {uses.slice(0, all ? uses.length : USES_SHOWN).map((u, n) => (
            <div key={`${u.at}-${n}`} className="a-li">
              <div className="a-li-main">
                <b>{title(u)}</b>
                <span>{[u.what, u.ok ? null : t('lockbox_refused'), dateByAge(unixToMs(u.at), nowMs)].filter(Boolean).join(' · ')}</span>
              </div>
            </div>
          ))}
        </div>
      )}
      {more > 0 && (
        <button type="button" className="a-btn quiet" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? t('lockbox_uses_fewer') : t('lockbox_uses_more', { n: more })}
        </button>
      )}
    </section>
  )
}

/** How far one agent may go with one tool. Nothing changes until "Done". */
export function LevelSheet({ box, off, busy, error, nowMs, onClose, item, caller, onLevel }: Shared & {
  item: LockboxItem
  caller: LockboxCaller
  onLevel: (access: Access, forSecs?: number) => void
}) {
  const now = levelOf(box, caller, item.name, nowMs)
  const [picked, setPicked] = useState<Shown>(now)
  const ends = endsAt(box, caller, item.name, nowMs)
  // Null on one that ends already, until the owner says otherwise: "Done" then leaves its end as it is.
  const [lasts, setLasts] = useState<Lasts | null>(ends ? null : 'always')
  const name = useId()
  const company = companyOf(caller.name)
  const pick = (l: Access) => {
    setPicked(l)
    if (lasts === null && l !== now) setLasts('always')
  }
  const done = () => {
    const same = picked === now && lasts === (ends ? null : 'always')
    if (same || picked === 'unset') return onClose()
    onLevel(picked, picked === 'off' ? undefined : secondsFor(lasts ?? 'always', nowMs))
  }
  const left = picked !== 'off' && picked !== 'unset' && lasts !== null && lasts !== 'always' ? afterEnd(box, caller, item.name, picked, nowMs) : undefined
  return (
    <Sheet
      title={t('lockbox_level_title', { who: caller.name, name: item.label })}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        <button type="button" className="a-btn block" disabled={off} onClick={done}>
          {t('lockbox_done')}
        </button>
      }
    >
      <fieldset className="lb-choices">
        <legend className="a-muted a-body-sm">{t('lockbox_level_question')}</legend>
        {now === 'unset' && picked === 'unset' && <p className="a-body-sm">{t('lockbox_level_unset_body')}</p>}
        {levelsFor(caller, isKey(item)).map((l) => {
          const Icon = LEVEL_ICON[l]
          return (
            <label key={l} className={`lb-choice ${LEVEL_TONE[l]}`}>
              <Icon className="a-ic" aria-hidden="true" />
              <span className="a-li-main">
                <b>{t(LEVEL_WORD[l])}</b>
                <span>{t(l === 'act' && isKey(item) ? 'lockbox_level_key_act_body' : BODY[l])}</span>
              </span>
              <input type="radio" name={name} checked={picked === l} disabled={off} onChange={() => pick(l)} />
            </label>
          )
        })}
      </fieldset>
      {picked !== 'off' && picked !== 'unset' && (
        <section className="flex flex-col gap-1" aria-label={t('lockbox_for_question')}>
          <p className="a-muted a-body-sm">{ends && lasts === null ? t('lockbox_ends', { when: ends }) : t('lockbox_for_question')}</p>
          <div className="a-chips">
            {LASTS.map(([how, word]) => (
              <button key={how} type="button" className="a-chip" aria-pressed={lasts === how} disabled={off} onClick={() => setLasts(how)}>
                {t(word)}
              </button>
            ))}
          </div>
          {left && <p className="a-body-sm">{t('lockbox_after', { then: left === 'unset' ? t('lockbox_after_asks') : t(LEVEL_WORD[left]) })}</p>}
        </section>
      )}
      <p className="a-muted a-body-sm">
        {company ? t('lockbox_level_goes_to', { who: caller.name, company }) : t('lockbox_level_goes_to_maker')}
      </p>
      <Trouble error={error} />
    </Sheet>
  )
}

/** One tool or key: who may use it, what used it, and turning it off or taking it out. */
export function ToolSheet({ box, off, busy, error, nowMs, onClose, item, fresh, onLevel, onAgain, onSwitch, onRemove }: Shared & {
  item: LockboxItem
  /** Its sign-in was finished a moment ago. */
  fresh: boolean
  onLevel: (caller: LockboxCaller) => void
  onAgain: () => void
  onSwitch: (on: boolean) => void
  onRemove: () => void
}) {
  const [removing, setRemoving] = useState(false)
  const key = isKey(item)
  const callers = box.callers ?? []
  const nameOf = (who: string) => callers.find((c) => whoName(c.who) === who)?.name ?? who
  return (
    <Sheet
      title={item.label}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        removing ? (
          <>
            <button type="button" className="a-btn secondary" onClick={() => setRemoving(false)}>{t('spend_cancel')}</button>
            <button type="button" className="a-btn danger" disabled={off} onClick={onRemove}>{t(key ? 'lockbox_remove_yes' : 'lockbox_disconnect_yes')}</button>
          </>
        ) : (
          <>
            <button type="button" className="a-btn quiet danger" disabled={off} onClick={() => setRemoving(true)}>{t(key ? 'lockbox_remove' : 'lockbox_disconnect')}</button>
            {(isGoogle(item) || isGitHub(item) || isTool(item)) && <button type="button" className="a-btn secondary" disabled={off} onClick={onAgain}>{t('lockbox_google_again')}</button>}
            <button type="button" className="a-btn secondary" disabled={off} onClick={() => onSwitch(!item.on)}>{t(item.on ? 'lockbox_switch_off' : 'lockbox_switch_on')}</button>
          </>
        )
      }
    >
      {fresh && (
        <div className="lb-fresh" role="status">
          <Check className="a-ic" aria-hidden="true" />
          <span className="a-li-main">
            <b>{t('lockbox_connected', { name: item.label })}</b>
            <span>{t('lockbox_connected_body')}</span>
          </span>
        </div>
      )}
      <p className="a-muted a-body-sm">{t('lockbox_only_to', { sites: item.origins.map(siteName).join(', ') })}</p>
      {!item.on && <p className="a-warn-t a-body-sm" role="status">{t('lockbox_off')}</p>}
      <section className="flex flex-col gap-2">
        <h3 className="a-grp lb-grp">{t('lockbox_may_use')}</h3>
        <div className="a-set lb-framed">
          <div className="a-li">
            <AgentMark name={t('note_who_hq')} kind="hq" />
            <div className="a-li-main">
              <b>{t('note_who_hq')}</b>
              <span>{t('lockbox_hq_asks')}</span>
            </div>
            <span className="a-muted a-body-sm">{t('lockbox_always')}</span>
          </div>
          {callers.map((c) => (
            <div key={whoKey(c.who)} className="a-li">
              <AgentMark name={c.name} kind={c.kind} />
              <div className="a-li-main"><b>{c.name}</b></div>
              <LevelChip level={levelOf(box, c, item.name, nowMs)} until={endsAt(box, c, item.name, nowMs)} who={c.name} name={item.label} disabled={off} onPress={() => onLevel(c)} />
            </div>
          ))}
        </div>
      </section>
      <Uses uses={box.uses.filter((u) => u.item === item.name)} title={(u) => nameOf(u.who)} nowMs={nowMs} />
      <Trouble error={error} />
    </Sheet>
  )
}

/** One agent: every tool and how far it goes there, and one press that shuts it out of all of them. */
export function AgentSheet({ box, off, busy, error, nowMs, onClose, caller, onLevel, onStop }: Shared & {
  caller: LockboxCaller
  onLevel: (item: LockboxItem) => void
  onStop: () => void
}) {
  const tools = toolsOf(box)
  const labelOf = (name: string) => box.items.find((i) => i.name === name)?.label ?? name
  const all = tools.length > 0 && tools.every((i) => levelOf(box, caller, i.name, nowMs) === 'off')
  return (
    <Sheet
      title={caller.name}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={!all && tools.length > 0 && <button type="button" className="a-btn quiet danger" disabled={off} onClick={onStop}>{t('lockbox_agent_stop', { who: caller.name })}</button>}
    >
      <section className="flex flex-col gap-2">
        <h3 className="a-grp lb-grp">{t('lockbox_agent_in_tools')}</h3>
        {tools.length === 0 ? (
          <p className="a-muted a-body-sm">{t('lockbox_tools_empty')}</p>
        ) : (
          <div className="a-set lb-framed">
            {tools.map((i) => (
              <div key={i.name} className="a-li">
                <ToolMark label={i.label} kind={isKey(i) ? 'key' : undefined} />
                <div className="a-li-main">
                  <b>{i.label}</b>
                  {!i.on && <span className="a-warn-t">{t('lockbox_off')}</span>}
                </div>
                <LevelChip level={levelOf(box, caller, i.name, nowMs)} until={endsAt(box, caller, i.name, nowMs)} who={caller.name} name={i.label} disabled={off} onPress={() => onLevel(i)} />
              </div>
            ))}
          </div>
        )}
      </section>
      <section className="flex flex-col gap-1">
        <h3 className="a-grp lb-grp">{t('lockbox_tab_logins')}</h3>
        <b>{t('lockbox_agent_logins')}</b>
        <p className="a-muted a-body-sm">{t('lockbox_agent_logins_body')}</p>
      </section>
      <Uses uses={box.uses.filter((u) => u.who === whoName(caller.who))} title={(u) => labelOf(u.item)} nowMs={nowMs} />
      <Trouble error={error} />
    </Sheet>
  )
}
