// Pure text and state helpers for the floor header, pane headers and end-desk dialog.
import { t, tn } from '../../../../hq-web/src/strings'
import { agentLook } from './agents'
import { tabLabel, type AgentRow } from './format'
import { panesOf } from './tree'
import type { DeskChanges, FileChange, Need, Node, Tab, View } from './types'

const SPLIT_KEYS = t('term_split_keys')
const NEXT_PANE_KEY = t('term_next_pane_key')
/** Most changed-file rows shown inside the End desk dialog before collapsing the rest. */
export const MAX_CHANGE_ROWS = 6

export type PaneEdge = 'working' | 'waiting' | 'idle'

/** The muted line under the floor name: how many desks are on the current tab, and the split keys
 * that actually exist in the Terminals menu. */
export function floorLine(root: Node): string {
  const count = panesOf(root).length
  if (count <= 1) return `${tn('term_helpers', 1)}. ${SPLIT_KEYS}`
  let desks = tn('term_helpers', count)
  if (count === 2 && root.kind === 'split') {
    desks = root.dir === 'right' ? t('term_two_side') : t('term_two_stacked')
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
    title: t('term_end_named_q', { label }),
    body: t('term_end_body', { name }),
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
    return { summary: t('term_folder_clean'), rows: [], more: null }
  }
  const rows = changes.files.slice(0, MAX_CHANGE_ROWS)
  const hidden = total - rows.length
  return {
    summary: tn('term_folder_keeps', total),
    rows,
    more: hidden > 0 ? t('term_and_more', { n: hidden }) : null,
  }
}
