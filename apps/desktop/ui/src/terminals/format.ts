// The small words and numbers of the sidebar and the status line.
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
  if (git.gone) return 'gone'
  return [git.behind > 0 ? `↓${git.behind}` : '', git.ahead > 0 ? `↑${git.ahead}` : ''].filter(Boolean).join(' ')
}

/** The branch line of a space's tooltip. The counts come from the last fetch: nothing here asks the remote. */
export function branchTip(git: GitInfo | undefined): string {
  if (!git?.branch) return ''
  const up = git.upstream
  if (git.gone) return `Branch ${git.branch}: ${up ?? 'its upstream'} was deleted (usually a merged pull request)`
  if (!up) return `Branch ${git.branch} (no upstream)`
  const behind = git.behind > 0 ? `${git.behind} behind ${up}` : ''
  const ahead = git.ahead > 0 ? `${git.ahead} ahead of ${up}` : ''
  if (!behind && !ahead) return `Branch ${git.branch}, level with ${up}`
  return `Branch ${git.branch}: ${[behind, ahead].filter(Boolean).join(', ')} (as of the last fetch)`
}

const DOTS = ['#83b3ba', '#d0b880', '#8ea7cf', '#ad97c6', '#9bb588', '#d5848b']

/** A space keeps its colour for good: it follows the number in its id (`s7`). */
export function dotColor(spaceId: string): string {
  const n = Number.parseInt(spaceId.slice(1), 10)
  return DOTS[(Number.isFinite(n) ? n : 0) % DOTS.length]
}

/** What a tab is called: its own name, else the title its pane set, else the shell's name. */
export function tabLabel(tab: Tab, info: PaneInfo | undefined): string {
  if (tab.name) return tab.name
  const title = info?.title?.trim()
  if (title) return title
  return 'zsh'
}

export interface AgentRow {
  pane: string
  space: string
  tab: string
  label: string
  need: PaneInfo['need']
  secs: number
  /** What the host reads the pane as (`claude`, `antigravity`...); the mark and the tooltip say which. */
  agent: string
}

const KINDS: Record<string, { name: string; color: string }> = {
  claude: { name: 'Claude Code', color: '#cf7051' },
  codex: { name: 'Codex', color: '#9bb588' },
  antigravity: { name: 'Antigravity', color: '#8ea7cf' },
  opencode: { name: 'opencode', color: '#d0b880' },
  copilot: { name: 'GitHub Copilot', color: '#ad97c6' },
  hermes: { name: 'Hermes', color: '#83b3ba' },
  pi: { name: 'Pi', color: '#d5848b' },
}

const OTHER_KIND = '#8d8e90'

/** What an agent is called to the person: `Claude Code`, `Antigravity`. A kind this build has never
 * heard of keeps the host's own word for it. */
export function agentName(kind: string | null | undefined): string {
  if (!kind) return 'An agent'
  return KINDS[kind]?.name ?? kind
}

/** The colour of an agent's mark. Only Claude Code has the crab; every other agent has its own colour. */
export function agentColor(kind: string | null | undefined): string {
  return (kind && KINDS[kind]?.color) || OTHER_KIND
}

/** `1 agent`, `3 agents`. */
export const agentsText = (n: number): string => `${n} agent${n === 1 ? '' : 's'}`

export const hasCrab = (kind: string | null | undefined): boolean => kind === 'claude'

/** The panes with an agent in them, with where each lives, ready for the Agents list. */
export function agentRows(view: View): AgentRow[] {
  const rows: AgentRow[] = []
  // A space with more than one agent says which, by what each one's title is.
  const perSpace = new Map<string, number>()
  for (const space of view.layout.spaces) {
    const n = space.tabs.reduce((sum, tab) => sum + paneIds(tab).filter((p) => view.panes[p]?.agent).length, 0)
    perSpace.set(space.id, n)
  }
  for (const space of view.layout.spaces) {
    for (const tab of space.tabs) {
      for (const pane of paneIds(tab)) {
        const info = view.panes[pane]
        if (!info?.agent) continue
        rows.push({
          pane,
          space: space.id,
          tab: tab.id,
          label: rowLabel(spaceTitle(space), info.title, (perSpace.get(space.id) ?? 0) > 1),
          need: info.need,
          secs: info.since_secs,
          agent: info.agent,
        })
      }
    }
  }
  return rows
}

/** The space's name, and when it holds several agents, what this one is doing. */
export function rowLabel(space: string, title: string | undefined, several: boolean): string {
  const t = title?.trim()
  return several && t ? `${space} · ${t}` : space
}

function paneIds(tab: Tab): string[] {
  const out: string[] = []
  const walk = (n: Tab['root']): void => {
    if (n.kind === 'pane') out.push(n.id)
    else {
      walk(n.a)
      walk(n.b)
    }
  }
  walk(tab.root)
  return out
}

export interface Groups {
  /** Waiting at a question or a permission: these come first. */
  blocked: AgentRow[]
  working: AgentRow[]
  /** Idle, or finished a turn. */
  idle: AgentRow[]
}

export function groups(rows: AgentRow[]): Groups {
  const longest = (a: AgentRow, b: AgentRow) => b.secs - a.secs
  const pick = (f: (r: AgentRow) => boolean) => rows.filter(f).sort(longest)
  return {
    blocked: pick((r) => r.need === 'blocked'),
    working: pick((r) => r.need === 'working'),
    idle: pick((r) => r.need !== 'blocked' && r.need !== 'working'),
  }
}

/** `6 working`, or nothing when none is. */
export function workingText(rows: AgentRow[]): string {
  const n = rows.filter((r) => r.need === 'working').length
  return n > 0 ? `${n} working` : ''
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
  agent: string | null
  label: string
  need: PaneInfo['need']
  secs: number
  purpose: string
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
  user: 'Started by HQ',
  ask: 'Started by HQ',
  stack: 'Started by HQ',
  mcp: 'Started by another coding session',
  connector: 'Started from a Claude connector',
}

const UNKNOWN_STARTER = 'Unknown starter'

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
      title = `Started by ${p ? helperLabel(p) : parent.slice(0, 8)}`
    } else if (kind) {
      title = STARTERS[kind] ?? UNKNOWN_STARTER
    } else {
      title = UNKNOWN_STARTER
    }
    const group = groups.get(title) ?? { title, rows: [] }
    group.rows.push({ name: h.name, agent: h.agent, label: helperLabel(h), need: h.need, secs: h.age_secs, purpose: h.meta?.purpose ?? '', cwd: h.cwd })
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
