import { whoName, type LockboxCaller } from '~/lib/lockboxApi'
import { levelsFor, startFor, whoKey, type Shown } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { AgentMark, LEVEL_ICON, LEVEL_TONE, LEVEL_WORD } from './LockboxMarks'

export type Picks = Record<string, Shown>

/** "Who may use it" on a sheet that adds something: shown before the sign-in, so nothing is given unseen. */
export function LockboxPick({ callers, apiKey = false, picks, disabled, onPick }: {
  callers: LockboxCaller[]
  /** A plain key: nobody starts with it. */
  apiKey?: boolean
  picks: Picks
  disabled: boolean
  onPick: (picks: Picks) => void
}) {
  return (
    <section className="flex flex-col gap-2" data-testid="lockbox-pick">
      <h3 className="a-grp lb-grp">{t('lockbox_may_use')}</h3>
      <div className="a-set lb-framed">
        <div className="a-li">
          <AgentMark name={t('note_who_hq')} kind="hq" />
          <div className="a-li-main">
            <b>{t('note_who_hq')}</b>
            <span>{t('lockbox_hq_own_chat')}</span>
          </div>
          <span className="a-muted a-body-sm">{t('lockbox_always')}</span>
        </div>
        {callers.map((c) => {
          const at = whoKey(c.who)
          const start = startFor(c, apiKey)
          const level = picks[at] ?? start
          const Icon = LEVEL_ICON[level]
          const options: Shown[] = [...(start === 'unset' ? (['unset'] as const) : []), ...levelsFor(c, apiKey)]
          return (
            <div key={at} className="a-li">
              <AgentMark name={c.name} kind={c.kind} />
              <div className="a-li-main">
                <b>{c.name}</b>
              </div>
              <span className={`lb-level ${LEVEL_TONE[level]}`}>
                <Icon className="a-ic" aria-hidden="true" />
                <select value={level} disabled={disabled} aria-label={`${c.name || whoName(c.who)}: ${t('lockbox_level_question')}`} onChange={(e) => onPick({ ...picks, [at]: e.target.value as Shown })}>
                  {options.map((l) => (
                    <option key={l} value={l}>{t(LEVEL_WORD[l])}</option>
                  ))}
                </select>
              </span>
            </div>
          )
        })}
      </div>
      <p className="a-muted a-body-sm">{t('lockbox_may_use_hint')}</p>
    </section>
  )
}
