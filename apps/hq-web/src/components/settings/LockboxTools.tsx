import { ChevronRight } from 'lucide-react'
import { isGitHub, isGoogle, isKey, siteName, type KnownTool, type Lockbox, type LockboxCaller, type LockboxItem } from '~/lib/lockboxApi'
import { endsAt, levelOf, toConnect, toolsOf, usersOf, whoKey } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { AgentMark, LEVEL_ICON, LEVEL_TONE, LEVEL_WORD, LevelChip, ToolMark } from './LockboxMarks'

const about = (i: LockboxItem): string => (isGoogle(i) ? t('lockbox_google_is') : isGitHub(i) ? t('lockbox_github_is') : isKey(i) ? t('lockbox_key_typed') : siteName(i.origins[0] ?? ''))

/** Every tool against every agent, where there is room for it. */
function LevelTable({ box, off, nowMs, onOpen, onAgent, onLevel }: Pick<LockboxToolsProps, 'box' | 'off' | 'nowMs' | 'onOpen' | 'onAgent' | 'onLevel'>) {
  const callers = box.callers ?? []
  return (
    <>
      <div className="a-set lb-scroll">
        <table className="lb-table">
          <thead>
            <tr>
              <th scope="col">{t('lockbox_col_tool')}</th>
              <th scope="col"><span className="lb-head"><AgentMark name={t('note_who_hq')} kind="hq" />{t('note_who_hq')}</span></th>
              {callers.map((c) => (
                <th key={whoKey(c.who)} scope="col">
                  <button type="button" className="lb-head" onClick={() => onAgent(c)}><AgentMark name={c.name} kind={c.kind} />{c.name}</button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {toolsOf(box).map((i) => (
              <tr key={i.name} data-testid="lockbox-item">
                <th scope="row">
                  <button type="button" className="lb-tool" onClick={() => onOpen(i)}>
                    <ToolMark label={i.label} kind={isKey(i) ? 'key' : undefined} />
                    <span className="a-li-main">
                      <b>{i.label}</b>
                      <span className={i.on ? undefined : 'a-warn-t'}>{i.on ? about(i) : t('lockbox_off')}</span>
                    </span>
                  </button>
                </th>
                <td><span className="a-muted a-body-sm">{t('lockbox_always')}</span></td>
                {callers.map((c) => (
                  <td key={whoKey(c.who)}>
                    <LevelChip level={levelOf(box, c, i.name, nowMs)} until={endsAt(box, c, i.name, nowMs)} who={c.name} name={i.label} disabled={off} onPress={() => onLevel(i, c)} />
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <ul className="lb-legend">
        {(['read', 'change', 'act'] as const).map((l) => {
          const Icon = LEVEL_ICON[l]
          return (
            <li key={l}>
              <Icon className={`a-ic ${LEVEL_TONE[l]}`} aria-hidden="true" />
              <span><b>{t(LEVEL_WORD[l])}</b> {t(l === 'read' ? 'lockbox_level_read_body' : l === 'change' ? 'lockbox_level_change_body' : 'lockbox_level_act_body')}</span>
            </li>
          )
        })}
      </ul>
    </>
  )
}

/** The same on a phone: who may use each tool in one line, and the rest behind a tap. */
function ToolList({ box, nowMs, onOpen }: Pick<LockboxToolsProps, 'box' | 'nowMs' | 'onOpen'>) {
  return (
    <div className="a-set">
      {toolsOf(box).map((i) => (
        <button key={i.name} type="button" className="a-li" data-testid="lockbox-item" onClick={() => onOpen(i)}>
          <ToolMark label={i.label} kind={isKey(i) ? 'key' : undefined} />
          <span className="a-li-main">
            <b>{i.label}</b>
            <span className={i.on ? undefined : 'a-warn-t'}>{i.on ? [t('note_who_hq'), ...usersOf(box, i.name, nowMs).map((c) => c.name)].join(', ') : t('lockbox_off')}</span>
          </span>
          <ChevronRight className="a-ic a-muted" aria-hidden="true" />
        </button>
      ))}
    </div>
  )
}

export interface LockboxToolsProps {
  box: Lockbox
  wide: boolean
  off: boolean
  nowMs: number
  onOpen: (item: LockboxItem) => void
  onAgent: (caller: LockboxCaller) => void
  onLevel: (item: LockboxItem, caller: LockboxCaller) => void
  onGoogle: () => void
  onGitHub: () => void
  /** A tool HQ knows the address of, or none to type one. */
  onTool: (known: KnownTool | null) => void
  onKey: () => void
}

/** The tools HQ is connected to, and one press for each it could be. */
export function LockboxTools({ box, wide, off, nowMs, onOpen, onAgent, onLevel, onGoogle, onGitHub, onTool, onKey }: LockboxToolsProps) {
  const tools = toolsOf(box)
  const List = wide ? LevelTable : ToolList
  const pick = (label: string, onPress: () => void, kind?: 'key' | 'more', mark = label) => (
    <button key={label} type="button" className="lb-pick" disabled={off} onClick={onPress}>
      <ToolMark label={mark} kind={kind} />
      {label}
    </button>
  )
  return (
    <>
      <p className="a-body-sm a-muted">{t('lockbox_tools_intro')}</p>
      {tools.length === 0 ? (
        <p className="a-body-sm">{t('lockbox_tools_empty')}</p>
      ) : (
        <List box={box} off={off} nowMs={nowMs} onOpen={onOpen} onAgent={onAgent} onLevel={onLevel} />
      )}
      <section aria-labelledby="lockbox-pick">
        <h3 id="lockbox-pick" className="a-grp">{t('lockbox_pick')}</h3>
        <div className="lb-picks">
          {pick(t(tools.some(isGoogle) ? 'lockbox_pick_google_more' : 'lockbox_pick_google'), onGoogle, undefined, t('lockbox_pick_google'))}
          {!tools.some(isGitHub) && pick(t('lockbox_pick_github'), onGitHub)}
          {toConnect(box).map((k) => pick(k.label, () => onTool(k)))}
          {pick(t('lockbox_tool_other'), () => onTool(null), 'more')}
          {pick(t('lockbox_pick_key'), onKey, 'key')}
        </div>
      </section>
    </>
  )
}
