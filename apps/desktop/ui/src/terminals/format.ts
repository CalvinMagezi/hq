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

/** `↓29`, `↑1`, both, or nothing. */
export function distance(git: GitInfo | undefined): string {
  if (!git) return ''
  return [git.behind > 0 ? `↓${git.behind}` : '', git.ahead > 0 ? `↑${git.ahead}` : ''].filter(Boolean).join(' ')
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
}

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

/** What a tab's agents ask of the person: `blocked` when one needs them, `working` when one is at
 * it, else nothing. For the mark on the tab. */
export function tabNeed(rows: AgentRow[], tab: string): 'blocked' | 'working' | undefined {
  const mine = rows.filter((r) => r.tab === tab)
  if (mine.some((r) => r.need === 'blocked')) return 'blocked'
  if (mine.some((r) => r.need === 'working')) return 'working'
  return undefined
}

/** A path as one word for a shell: single quotes, with any single quote inside closed and reopened. */
export function shellQuote(path: string): string {
  return /^[A-Za-z0-9_@%+=:,./-]+$/.test(path) ? path : `'${path.replace(/'/g, `'\\''`)}'`
}
