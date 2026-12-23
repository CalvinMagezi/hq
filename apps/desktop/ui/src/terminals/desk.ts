// Pure text and state helpers for the floor header, pane headers and end-desk dialog.
import { agentLook } from './agents'
import { tabLabel, type AgentRow } from './format'
import { panesOf } from './tree'
import type { DeskChanges, FileChange, Need, Node, Tab, View } from './types'

const SPLIT_KEYS = 'Cmd D splits right, Shift Cmd D splits down'
const NEXT_PANE_KEY = 'Option Cmd Right next pane'
/** Most changed-file rows shown inside the End desk dialog before collapsing the rest. */
export const MAX_CHANGE_ROWS = 6

export type PaneEdge = 'working' | 'waiting' | 'idle'

/** The muted line under the floor name: how many desks are on the current tab, and the split keys
 * that actually exist in the Terminals menu. */
export function floorLine(root: Node): string {
  const count = panesOf(root).length
  if (count <= 1) return `1 helper. ${SPLIT_KEYS}`
  let desks = `${count} helpers`
  if (count === 2 && root.kind === 'split') {
    desks = root.dir === 'right' ? '2 helpers side by side' : '2 helpers stacked'
  }
  return `${desks}. ${SPLIT_KEYS}, ${NEXT_PANE_KEY}`
}

/** Which state edge a pane header paints on its left. */
export function paneEdge(need: Need | undefined): PaneEdge {
  if (need === 'working') return 'working'
  if (need === 'blocked') return 'waiting'
  return 'idle'
}

export interface PaneHeaderData {
  agent: string | null
  label: string
  edge: PaneEdge
}

/** What a pane's thin header row shows: the same label as the sidebar row when an agent runs
 * there, else the tab's label. */
export function paneHeaderData(view: View, tab: Tab, paneId: string, rows: AgentRow[]): PaneHeaderData {
  const row = rows.find((r) => r.pane === paneId)
  const info = view.panes[paneId]
  return {
    agent: info?.agent ?? null,
    label: row ? row.label : tabLabel(tab, info),
    edge: paneEdge(info?.need),
  }
}

/** Title and body for the centred modal that asks before ending a desk with an agent. */
export function endDeskCopy(label: string, agentKind: string | null | undefined): { title: string; body: string } {
  const name = agentLook(agentKind).name
  return {
    title: `End ${label}?`,
    body: `${name} stops now. What it changed on disk stays.`,
  }
}

export interface ChangesPresentation {
  summary: string
  rows: FileChange[]
  more: string | null
}

/** Formats uncommitted folder changes for the End desk dialog: summary line, up to six rows, and overflow note. */
export function formatDeskChanges(changes: DeskChanges): ChangesPresentation {
  const total = Math.max(changes.total, changes.files.length)
  if (total === 0) {
    return { summary: 'Nothing in its folder is uncommitted.', rows: [], more: null }
  }
  const noun = total === 1 ? 'changed file' : 'changed files'
  const rows = changes.files.slice(0, MAX_CHANGE_ROWS)
  const hidden = total - rows.length
  return {
    summary: `Its folder keeps ${total} ${noun} that are not committed.`,
    rows,
    more: hidden > 0 ? `and ${hidden} more` : null,
  }
}
