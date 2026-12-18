// What the Rust side sends, as plain data. Mirrors crates/hq-desktop/src/terminals.

export type Dir = 'right' | 'down'

export interface PaneSpec {
  id: string
  folder: string
  argv?: string[]
}

export type Node = ({ kind: 'pane' } & PaneSpec) | { kind: 'split'; id: string; dir: Dir; ratio: number; a: Node; b: Node }

export interface Tab {
  id: string
  name?: string
  root: Node
  focus: string
}

export interface Space {
  id: string
  name?: string
  folder: string
  tabs: Tab[]
  active_tab: string
}

export interface Layout {
  version: number
  spaces: Space[]
  active?: string
}

export interface GitInfo {
  branch: string | null
  ahead: number
  behind: number
  /** The branch this one follows, such as `origin/main`. */
  upstream?: string | null
  /** The upstream was deleted: the counts mean nothing. */
  gone?: boolean
}

export interface FileChange {
  path: string
  added: number | null
  removed: number | null
  untracked: boolean
}

export interface DeskChanges {
  files: FileChange[]
  truncated: boolean
  total: number
}

export type Need = 'blocked' | 'done' | 'working' | 'idle' | 'unknown' | 'exited'

export interface PaneInfo {
  name: string
  agent: string | null
  need: Need
  title: string
  cwd: string
  quiet_secs: number
  age_secs: number
  pid: number | null
  since_secs: number
  asks?: string | null
  /** What whoever started it said (`spawned_by_kind`, `spawned_by`, `purpose`, `label`). */
  meta?: Record<string, string>
}

export interface InstalledAgent {
  id: string
  name: string
}

export interface View {
  layout: Layout
  git: Record<string, GitInfo>
  reachable: boolean
  panes: Record<string, PaneInfo>
  /** The helpers HQ started on this computer, apart from this window's own terminals. */
  helpers?: PaneInfo[]
  /** Browser lanes on this computer, newest first (`hq_desktop::terminals::lanes`). Absent from an older shell. */
  lanes?: BrowserLane[]
  /** Coding helpers found installed on this computer (`hq_desktop::helpers::SPECS`). */
  agents?: InstalledAgent[]
  home: string
}

export type LaneState = 'starting' | 'running' | 'waiting' | 'passed' | 'failed' | 'stopped'

/** One browser test lane, as the runner's file `~/.hq/desktop/lanes/<id>.json` says it. */
export interface BrowserLane {
  id: string
  engine: 'ekyuma' | 'chromium'
  title: string
  /** An origin only. */
  target: string
  state: LaneState
  step: string
  steps_done: number
  steps_total: number | null
  started_at: number
  ended_at: number | null
  /** `hq`, `helper:<name>` or `owner`. */
  started_by: string
  trace: string | null
  frame: string | null
  /** The terminal or helper that drives the lane. */
  pane: string | null
}

export type Action =
  | { type: 'new_space'; folder: string }
  | { type: 'new_tab'; space: string; pane?: string }
  | { type: 'new_desk'; space: string; agent: string; job: string; branch: string }
  | { type: 'split'; pane: string; dir: Dir }
  | { type: 'close_pane'; pane: string }
  | { type: 'close_tab'; tab: string }
  | { type: 'close_space'; space: string }
  | { type: 'focus'; pane: string }
  | { type: 'show_space'; space: string }
  | { type: 'show_tab'; tab: string }
  | { type: 'set_ratio'; split: string; ratio: number }
  | { type: 'rename_space'; space: string; name: string | null }
  | { type: 'rename_tab'; tab: string; name: string | null }
  | { type: 'move_space'; space: string; to: number }
  | { type: 'move_tab'; tab: string; to: number }
  | { type: 'move_pane'; pane: string; side: 'left' | 'right' | 'up' | 'down' }
  | { type: 'break_pane'; pane: string }
  | { type: 'merge_tab'; tab: string; into: string; dir: Dir }

/** One piece of what a pane shows or says, as the host sends it. */
export interface PaneEvent {
  pane: string
  kind: 'scrollback' | 'screen' | 'out' | 'exit' | 'closed'
  data?: string
  rows?: number
  cols?: number
  code?: number
  reason?: string
}

/** Desktop mods, as `hq_desktop::mods::View` sends them. */
export interface ModTheme {
  background: string
  foreground: string
  accent: string
  sidebar?: string
  cursor?: string
  selection?: string
  ansi?: string[]
  font_size?: number
}

export type ModStanding = 'on' | 'off' | 'new' | 'changed' | 'broken'

export interface ModRow {
  id: string
  name: string
  standing: ModStanding
  summary: string[]
  problems: string[]
}

export interface ModAction {
  mod: string
  id: string
  label: string
  folder: string
  run: string
  in: 'new_tab' | 'new_space' | 'this_pane'
  key_label?: string | null
  key?: { shift: boolean; option: boolean; key: string } | null
}

export interface ModsView {
  rows: ModRow[]
  theme: ModTheme | null
  actions: ModAction[]
  too_many: boolean
}
