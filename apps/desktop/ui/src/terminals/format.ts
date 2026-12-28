// The small words and numbers of the sidebar and the status line.
import { t as say, tn as sayN } from '../../../../hq-web/src/strings'
import { agentLook } from './agents'
import { panesOf } from './tree'
import type { GitInfo, PaneInfo, Space, Tab, View } from './types'

/** `<1m`, `2m`, `41m`, `1h`, `3d`: how long an agent has been at it. */
export function elapsed(secs: number): string {
  if (secs < 60) return '<1m'
  const m = Math.floor(secs / 60)
  if (m < 60) return `${m}m`
  const h = Math.floor(m / 60)
  if (h < 24) return `${h}h`
  return `${Math.floor(h / 24)}d`
}

/** `10:48`, 24 hours, in the person's own time. */
export function clock(now: Date): string {
  const two = (n: number) => String(n).padStart(2, '0')
  return `${two(now.getHours())}:${two(now.getMinutes())}`
}

/** Milliseconds until the clock's minute changes, plus a moment so it is past the change when it looks. */
export function untilNextMinute(nowMs: number): number {
  return 60_000 - (nowMs % 60_000) + 50
}

export function folderName(folder: string): string {
  const parts = folder.split('/').filter(Boolean)
  return parts[parts.length - 1] ?? folder
}

export function spaceTitle(space: Space): string {
  return space.name ?? folderName(space.folder)
}

/** The letter a collapsed sidebar shows for a space: the first letter or digit of its title. */
export function initial(title: string): string {
  const match = title.match(/[\p{L}\p{N}]/u)
  return match ? match[0].toUpperCase() : '·'
}

/** `↓29`, `↑1`, both, `gone` for a branch whose upstream was deleted, or nothing. */
export function distance(git: GitInfo | undefined): string {
  if (!git) return ''
  if (git.gone) return say('term_upstream_gone')
  return [git.behind > 0 ? `↓${git.behind}` : '', git.ahead > 0 ? `↑${git.ahead}` : ''].filter(Boolean).join(' ')
}

/** Whether a floor's row carries its branch. `main` or `master` with nothing else to tell says
 * nothing a person needs, and leaving it out keeps the row one line, so more floors fit. */
export function showsBranch(git: GitInfo | undefined, shared: boolean): boolean {
  if (!git?.branch) return false
  return shared || distance(git) !== '' || (git.branch !== 'main' && git.branch !== 'master')
}

/** The branch line of a space's tooltip. The counts come from the last fetch: nothing here asks the remote. */
export function branchTip(git: GitInfo | undefined): string {
  if (!git?.branch) return ''
  const up = git.upstream
  if (git.gone) return say('term_branch_gone', { branch: git.branch, upstream: up ?? say('term_its_upstream') })
  if (!up) return say('term_branch_no_upstream', { branch: git.branch })
  const behind = git.behind > 0 ? say('term_behind', { n: git.behind, upstream: up }) : ''
  const ahead = git.ahead > 0 ? say('term_ahead', { n: git.ahead, upstream: up }) : ''
  if (!behind && !ahead) return say('term_branch_level', { branch: git.branch, upstream: up })
  return say('term_branch_apart', { branch: git.branch, apart: [behind, ahead].filter(Boolean).join(', ') })
}

const DOTS = ['#83b3ba', '#d0b880', '#8ea7cf', '#ad97c6', '#9bb588', '#d5848b']

/** A space keeps its colour for good: it follows the number in its id (`s7`). */
export function dotColor(spaceId: string): string {
  const n = Number.parseInt(spaceId.slice(1), 10)
  return DOTS[(Number.isFinite(n) ? n : 0) % DOTS.length]
}

/** A title without the status glyph an agent puts in front of it (Claude Code's `✳` and its braille spinner).
 * The sidebar and the strip already show the status; the glyph takes room, and a spinning one redraws them. */
export function cleanTitle(title: string | undefined): string {
  return (title ?? '').replace(/^\s*[✢✳✶✻✽\u2800-\u28ff]+\s+/u, '').trim()
}

/** What a tab is called: its own name, else the title its pane set, else the folder its shell moved to
 * (`floor` is the floor's own folder), else the agent running in it, else the shell's name. */
export function tabLabel(tab: Tab, info: PaneInfo | undefined, floor?: string): string {
  if (tab.name) return tab.name
  const title = cleanTitle(info?.title)
  if (title) return title
  if (floor && info?.cwd && folderName(info.cwd) !== folderName(floor)) return folderName(info.cwd)
  // An agent that set no title is still not "a shell".
  if (info?.agent) return agentLook(info.agent).name
  return 'zsh'
}

export interface AgentRow {
  pane: string
  space: string
  tab: string
  label: string
  /** The agent kind the host read from the process list (`claude`, `antigravity`, ...). */
  agent: string | null
  need: PaneInfo['need']
  secs: number
}

/** `1 helper`, `3 helpers`. */
export const agentsText = (n: number): string => sayN('term_agents', n)

/** The panes with an agent in them, with where each lives, ready for the Agents list. */
export function agentRows(view: View): AgentRow[] {
  const rows: AgentRow[] = []
  // A space with more than one agent says which, by what each one's title is.
  const perSpace = new Map<string, number>()
  for (const space of view.layout.spaces) {
    const n = space.tabs.reduce((sum, tab) => sum + panesOf(tab.root).filter((p) => view.panes[p]?.agent).length, 0)
    perSpace.set(space.id, n)
  }
  for (const space of view.layout.spaces) {
    for (const tab of space.tabs) {
      for (const pane of panesOf(tab.root)) {
        const info = view.panes[pane]
        if (!info?.agent) continue
        rows.push({
          pane,
          space: space.id,
          tab: tab.id,
          label: rowLabel(spaceTitle(space), info.title, (perSpace.get(space.id) ?? 0) > 1),
          agent: info.agent,
          need: info.need,
          secs: info.since_secs,
        })
      }
    }
  }
  return rows
}

/** The space's name. When it holds several agents, what this one is doing comes first: a narrow sidebar cuts the
 * end, and the floor's name is the part they share. */
export function rowLabel(space: string, title: string | undefined, several: boolean): string {
  const t = cleanTitle(title)
  return several && t && t !== space ? `${t} · ${space}` : space
}

export interface Groups {
  /** Waiting at a question or a permission: these come first. */
  blocked: AgentRow[]
  working: AgentRow[]
  /** Idle, or finished a turn. */
  idle: AgentRow[]
  /** Running, but the host has no rules for this agent, so it cannot say what it is doing. Kept
   * apart from Idle: calling a busy agent idle is a false statement. */
  unread: AgentRow[]
}

export function groups(rows: AgentRow[]): Groups {
  const longest = (a: AgentRow, b: AgentRow) => b.secs - a.secs
  const pick = (f: (r: AgentRow) => boolean) => rows.filter(f).sort(longest)
  return {
    blocked: pick((r) => r.need === 'blocked'),
    working: pick((r) => r.need === 'working'),
    idle: pick((r) => r.need !== 'blocked' && r.need !== 'working' && r.need !== 'unknown'),
    unread: pick((r) => r.need === 'unknown'),
  }
}

/** What the Agents and Helpers lists show, as one string: it changes only when something a person
 * can see changes. Seconds are shown as minutes, so the lists are not rebuilt every poll (a rebuild
 * between a press and its release swallows the click, and drops the hover and scroll). */
export function listsKey(rows: AgentRow[], helpers: PaneInfo[]): string {
  return JSON.stringify([
    rows.map((r) => [r.pane, r.space, r.tab, r.label, r.agent, r.need, elapsed(r.secs)]),
    helpers.map((h) => [h.name, h.agent, h.need, h.title, h.cwd, elapsed(h.age_secs), h.meta]),
  ])
}

/** `6 working`, or nothing when none is. */
export function workingText(rows: AgentRow[]): string {
  const n = rows.filter((r) => r.need === 'working').length
  return n > 0 ? say('term_n_working', { n }) : ''
}

/** The new-space field starts as `~/`. A whole path typed or pasted after it (`~/~/code`, `~//Users/me/code`)
 * replaces that start instead of being added to it. */
export function wholePath(typed: string): string {
  if (!typed.startsWith('~/')) return typed
  const rest = typed.slice(2)
  return rest.startsWith('/') || rest.startsWith('~') ? rest : typed
}

export interface HelperRow {
  name: string
  label: string
  agent: string | null
  need: PaneInfo['need']
  secs: number
  purpose: string
  /** The name HQ started it under, which tells two profiles of one agent apart. */
  harness: string
  cwd: string
}

export interface HelperGroup {
  /** Who started these: `Started by HQ`, `Started by <a helper>` and so on. */
  title: string
  rows: HelperRow[]
}

/** Who started a helper, by the host's `spawned_by_kind`. Nobody types helpers into existence any more, so
 * there is no "you": what HQ starts for the owner (chat, a question, its own task work) is HQ's. */
const STARTERS: Record<string, string> = {
  user: say('term_by_hq'),
  ask: say('term_by_hq'),
  stack: say('term_by_hq'),
  mcp: say('term_by_session'),
  connector: say('term_by_connector'),
}

const UNKNOWN_STARTER = say('term_unknown_starter')

function helperLabel(h: PaneInfo): string {
  return h.meta?.label?.trim() || h.title.trim() || h.name
}

/** The helpers grouped by who started them, in the order the groups first appear (the host lists
 * those that need the person first). A helper started by another helper is under that helper's
 * name when it is still running, and under a short id when it is not. */
export function helperGroups(helpers: PaneInfo[]): HelperGroup[] {
  const byName = new Map(helpers.map((h) => [h.name, h]))
  const groups = new Map<string, HelperGroup>()
  for (const h of helpers) {
    const parent = h.meta?.spawned_by
    const kind = h.meta?.spawned_by_kind
    let title: string
    if (parent) {
      const p = byName.get(parent)
      title = say('term_by_named', { name: p ? helperLabel(p) : parent.slice(0, 8) })
    } else if (kind) {
      title = STARTERS[kind] ?? UNKNOWN_STARTER
    } else {
      title = UNKNOWN_STARTER
    }
    const group = groups.get(title) ?? { title, rows: [] }
    group.rows.push({ name: h.name, label: helperLabel(h), agent: h.agent, need: h.need, secs: h.age_secs, purpose: h.meta?.purpose ?? '', harness: h.meta?.harness ?? '', cwd: h.cwd })
    groups.set(title, group)
  }
  return [...groups.values()]
}

/** What a tab's agents ask of the person: `blocked` when one needs them, `working` when one is at
 * it, else nothing. For the mark on the tab. */
export function tabNeed(rows: AgentRow[], tab: string): 'blocked' | 'working' | undefined {
  const mine = rows.filter((r) => r.tab === tab)
  if (mine.some((r) => r.need === 'blocked')) return 'blocked'
  if (mine.some((r) => r.need === 'working')) return 'working'
  return undefined
}

/** What a space's agents ask of the person, for the mark on its row: like `tabNeed`, for every tab at once. */
export function spaceNeed(rows: AgentRow[], space: string): 'blocked' | 'working' | undefined {
  const mine = rows.filter((r) => r.space === space)
  if (mine.some((r) => r.need === 'blocked')) return 'blocked'
  if (mine.some((r) => r.need === 'working')) return 'working'
  return undefined
}

/** A path as one word for a shell: single quotes, with any single quote inside closed and reopened. */
export function shellQuote(path: string): string {
  return /^[A-Za-z0-9_@%+=:,./-]+$/.test(path) ? path : `'${path.replace(/'/g, `'\\''`)}'`
}
