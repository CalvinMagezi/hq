import { Lock, LockOpen } from 'lucide-react'
import { isGitHub, isGoogle, isLogin, type Access, type BeginGitHub, type BeginGoogle, type BeginTool, type BrowserChoice, type KnownTool, type Lockbox, type LockboxCaller, type LockboxItem, type LockboxPermission, type NewKey } from '~/lib/lockboxApi'
import { whoKey } from '~/lib/lockboxLevels'
import { t, type StringKey } from '~/strings'
import { ConnectGitHub } from './ConnectGitHub'
import { ConnectGoogle } from './ConnectGoogle'
import { ConnectTool } from './ConnectTool'
import { AddKey } from './LockboxAddKey'
import { LockboxAgents, LockboxOthers } from './LockboxAgents'
import { LockboxLogins, LoginSheet } from './LockboxLogins'
import { AgentSheet, LevelSheet, ToolSheet } from './LockboxSheets'
import type { SignInShown } from './LockboxSignIn'
import { LockboxTools } from './LockboxTools'

export type LockboxTab = 'tools' | 'logins' | 'agents'
const TAB_WORD: Record<LockboxTab, StringKey> = { tools: 'lockbox_tab_tools', logins: 'lockbox_tab_logins', agents: 'lockbox_tab_agents' }

/** The one sheet that is open. A level sheet remembers what it was opened from. */
export type LockboxSheet =
  /** `fresh`: its sign-in was finished a moment ago. */
  | { kind: 'item'; name: string; fresh?: boolean }
  | { kind: 'agent'; who: string }
  | { kind: 'level'; name: string; who: string; from: LockboxSheet | null }
  | { kind: 'key' | 'login' }
  /** A Google sign-in: the name of one to renew, empty for a new one. */
  | { kind: 'google'; again: string }
  | { kind: 'github'; again: string }
  /** The same for another tool, or one HQ knows the address of. */
  | { kind: 'tool'; again?: string; known?: KnownTool }

export interface LockboxViewProps {
  box: Lockbox
  tab: LockboxTab
  onTab: (tab: LockboxTab) => void
  /** Room for every tool against every agent. The agents then have no tab of their own. */
  wide: boolean
  busy: boolean
  canChange: boolean
  error: string | null
  sheet: LockboxSheet | null
  onSheet: (sheet: LockboxSheet | null) => void
  onAdd: (key: NewKey) => void
  onRemove: (name: string) => void
  onSwitch: (name: string, on: boolean) => void
  onShut: (shut: boolean) => void
  /** One caller's level for one item, or for all of them. */
  onLevel: (caller: LockboxCaller, access: Access, item: string | undefined, back: LockboxSheet | null, forSecs?: number) => void
  onDisallow: (p: LockboxPermission) => void
  onImport: (csv: string) => void
  onBeginGoogle: BeginGoogle
  onFinishGoogle: (address: string) => void
  onBeginGitHub: BeginGitHub
  onBeginTool: BeginTool
  onFinishTool: (address: string) => void
  /** The login whose "Sign in" was pressed, and how that stands. */
  signIn?: SignInShown | null
  onSignIn: (name: string, where?: BrowserChoice) => void
  onAnswerSignIn: (card: string, yes: boolean) => void
  onCloseSignIn: () => void
  nowMs?: number
}

/** Settings > Lockbox: the tools HQ is connected to, the website logins, and how far each agent may go. */
export function LockboxView(props: LockboxViewProps) {
  const { box, wide, busy, canChange, error, sheet, onSheet, onTab, onShut, onDisallow, nowMs = Date.now() } = props
  const off = busy || !canChange
  const tabs: LockboxTab[] = wide ? ['tools', 'logins'] : ['tools', 'logins', 'agents']
  const tab = tabs.includes(props.tab) ? props.tab : 'tools'
  const openLevel = (item: LockboxItem, caller: LockboxCaller) => onSheet({ kind: 'level', name: item.name, who: whoKey(caller.who), from: null })
  const openAgent = (caller: LockboxCaller) => onSheet({ kind: 'agent', who: whoKey(caller.who) })
  const shut = !box.shut && box.items.length > 0 && (
    <button type="button" className={wide ? 'a-btn secondary compact' : 'a-btn quiet danger self-start'} disabled={off} onClick={() => onShut(true)}>
      {t('lockbox_shut_now')}
    </button>
  )
  return (
    <div className="lb flex flex-col gap-4">
      {error && sheet === null && <p role="alert" className="a-body-sm a-warn-t">{error}</p>}
      {box.shut ? (
        <div className="a-card" data-testid="lockbox-shut">
          <b className="flex items-center gap-2"><Lock className="a-ic" aria-hidden="true" />{t('lockbox_is_shut')}</b>
          <span className="a-muted">{t('lockbox_is_shut_body')}</span>
          <button type="button" className="a-btn" disabled={off} onClick={() => onShut(false)}>{t('lockbox_open')}</button>
        </div>
      ) : (
        box.trouble && <p role="status" className="a-body-sm a-warn-t">{box.trouble}</p>
      )}
      <div className="lb-top">
        <div className="a-tabs fit" role="tablist" aria-label={t('row_lockbox')}>
          {tabs.map((k) => (
            <button key={k} type="button" role="tab" className="a-tab" aria-selected={k === tab} onClick={() => onTab(k)}>{t(TAB_WORD[k])}</button>
          ))}
        </div>
        {wide && !box.shut && <span className="a-muted a-body-sm flex items-center gap-2"><LockOpen className="a-ic" aria-hidden="true" />{t('lockbox_is_open')}</span>}
        {wide && shut}
      </div>
      {tab === 'tools' && (
        <LockboxTools
          box={box}
          wide={wide}
          off={off}
          nowMs={nowMs}
          onOpen={(i) => onSheet({ kind: 'item', name: i.name })}
          onAgent={openAgent}
          onLevel={openLevel}
          onGoogle={() => onSheet({ kind: 'google', again: '' })}
          onGitHub={() => onSheet({ kind: 'github', again: '' })}
          onTool={(known) => onSheet({ kind: 'tool', known: known ?? undefined })}
          onKey={() => onSheet({ kind: 'key' })}
        />
      )}
      {tab === 'logins' && (
        <LockboxLogins
          box={box}
          wide={wide}
          off={off}
          signIn={props.signIn ?? null}
          onSignIn={props.onSignIn}
          onAnswerSignIn={props.onAnswerSignIn}
          onCloseSignIn={props.onCloseSignIn}
          onOpen={(i) => onSheet({ kind: 'item', name: i.name })}
          onTool={(known) => onSheet({ kind: 'tool', known })}
          onNew={() => onSheet({ kind: 'login' })}
          onImport={props.onImport}
        />
      )}
      {tab === 'agents' && <LockboxAgents box={box} nowMs={nowMs} onAgent={openAgent} />}
      {(tab === 'agents' || (wide && tab === 'tools')) && <LockboxOthers box={box} off={off} onDisallow={onDisallow} />}
      {tab === 'agents' && shut}
      {sheet && <OpenSheet {...props} sheet={sheet} off={off} nowMs={nowMs} />}
    </div>
  )
}

function OpenSheet({ sheet, off, nowMs, box, busy, error, onSheet, ...on }: LockboxViewProps & { sheet: LockboxSheet; off: boolean; nowMs: number }) {
  const close = () => onSheet(null)
  const shared = { box, off, busy, error, nowMs, onClose: close }
  const callers = box.callers ?? []
  const itemOf = (name: string) => box.items.find((i) => i.name === name)
  const callerOf = (who: string) => callers.find((c) => whoKey(c.who) === who)
  switch (sheet.kind) {
    case 'item': {
      const item = itemOf(sheet.name)
      if (!item) return null
      const same = { onSwitch: (to: boolean) => on.onSwitch(item.name, to), onRemove: () => on.onRemove(item.name) }
      if (isLogin(item)) {
        return <LoginSheet box={box} item={item} off={off} busy={busy} error={error} onClose={close} {...same} />
      }
      return (
        <ToolSheet
          {...shared}
          {...same}
          item={item}
          fresh={sheet.fresh === true}
          onLevel={(c) => onSheet({ kind: 'level', name: item.name, who: whoKey(c.who), from: sheet })}
          onAgain={() => onSheet(isGoogle(item) ? { kind: 'google', again: item.name } : isGitHub(item) ? { kind: 'github', again: item.name } : { kind: 'tool', again: item.name })}
        />
      )
    }
    case 'agent': {
      const caller = callerOf(sheet.who)
      if (!caller) return null
      return (
        <AgentSheet
          {...shared}
          caller={caller}
          onLevel={(i) => onSheet({ kind: 'level', name: i.name, who: sheet.who, from: sheet })}
          onStop={() => on.onLevel(caller, 'off', undefined, sheet)}
        />
      )
    }
    case 'level': {
      const [item, caller] = [itemOf(sheet.name), callerOf(sheet.who)]
      if (!item || !caller) return null
      return <LevelSheet {...shared} key={`${sheet.name} ${sheet.who}`} onClose={() => onSheet(sheet.from)} item={item} caller={caller} onLevel={(access, forSecs) => on.onLevel(caller, access, item.name, sheet.from, forSecs)} />
    }
    case 'key':
    case 'login':
      return <AddKey box={box} login={sheet.kind === 'login'} busy={busy} error={error} onAdd={on.onAdd} onClose={close} />
    case 'google':
      return <ConnectGoogle again={sheet.again} hasClient={box.items.some(isGoogle)} callers={callers} busy={busy} error={error} onBegin={on.onBeginGoogle} onFinish={on.onFinishGoogle} onClose={close} />
    case 'github':
      return <ConnectGitHub again={sheet.again} callers={callers} busy={busy} error={error} onBegin={on.onBeginGitHub} onClose={close} />
    case 'tool':
      return <ConnectTool again={sheet.again === undefined ? undefined : itemOf(sheet.again)} known={sheet.known} callers={callers} busy={busy} error={error} onBegin={on.onBeginTool} onFinish={on.onFinishTool} onClose={close} />
  }
}
