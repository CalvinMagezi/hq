// The Map room: every agent in the person's terminals and every helper HQ
// started, in one list, sorted by what it needs from the person. The model is pure (no page, no
// Tauri) so `bun test` runs it; `drawFleet` only paints what the model says. Whatever a pane or a
// starter said about itself is somebody else's text: it goes in with `textContent` and nothing else.
import { t as say, tn as sayN } from '../../../../hq-web/src/strings'
import { agentLook } from './agents'
import { agentMark } from './agentmark'
import { agentRows, elapsed, helperGroups, spaceTitle } from './format'
import { lanesLine } from './lanes'
import { panesOf } from './tree'
import type { PaneInfo, View } from './types'

/** Where a row stands, in the person's terms. Needs you comes first because it is the only one that waits on them. */
export type Phase = 'needs' | 'working' | 'unread' | 'finished' | 'idle' | 'ended'

export interface FleetRow {
  key: string
  kind: 'terminal' | 'helper'
  label: string
  /** The program, as the host recognised it (`claude`, `codex`), or empty. */
  agent: string
  phase: Phase
  /** How long it has been in this phase. */
  secs: number
  /** Who started it: `Started by HQ` for a helper, the space for a terminal. */
  startedBy: string
  /** What it was started for, when whoever started it said. */
  purpose: string
  /** Its folder, with the home folder written as `~`. */
  where: string
  /** For a terminal: where to take the window to show it. */
  space?: string
  tab?: string
  /** The pane id of a terminal, or the name of a helper. */
  pane: string
}

export interface FleetSection {
  phase: Phase
  title: string
  rows: FleetRow[]
}

export interface Fleet {
  rows: FleetRow[]
  sections: FleetSection[]
  counts: Record<Phase, number>
  /** False when the terminal host does not answer: what is listed is then what was last seen, if anything. */
  reachable: boolean
}

const ORDER: Phase[] = ['needs', 'working', 'unread', 'finished', 'idle', 'ended']

const TITLE: Record<Phase, string> = {
  needs: say('term_needs_you'),
  working: say('term_working'),
  unread: say('term_unread'),
  finished: say('term_finished_turn'),
  idle: say('term_idle'),
  ended: say('term_ended'),
}

export function phaseOf(need: PaneInfo['need']): Phase {
  switch (need) {
    case 'blocked':
      return 'needs'
    case 'working':
      return 'working'
    case 'done':
      return 'finished'
    case 'exited':
      return 'ended'
    case 'unknown':
      // An agent the host has no rules for: running, and nothing more is claimed.
      return 'unread'
    default:
      return 'idle'
  }
}

/** `~/code/hq` for a path under the home folder. */
export function shortPath(path: string, home: string): string {
  if (!path) return ''
  if (home && path === home) return '~'
  return home && path.startsWith(`${home}/`) ? `~${path.slice(home.length)}` : path
}

/** What the state says in words, with how long: never colour alone. */
export function stateText(phase: Phase, secs: number): string {
  const t = elapsed(secs)
  switch (phase) {
    case 'needs':
      return say('term_waiting_for', { time: t })
    case 'working':
      return say('term_working_for', { time: t })
    case 'finished':
      return say('term_finished_ago', { time: t })
    case 'ended':
      return say('term_ended_ago', { time: t })
    case 'unread':
      return say('term_unread_for', { time: t })
    default:
      return say('term_idle_for', { time: t })
  }
}

/** The whole fleet of `view`. Within a phase, those waiting or working the longest come first; a
 * finished or idle one that moved most lately comes first. */
export function fleetOf(view: View): Fleet {
  const rows: FleetRow[] = []
  const home = view.home
  const byTerm = new Map(agentRows(view).map((r) => [r.pane, r]))
  for (const space of view.layout.spaces) {
    for (const tab of space.tabs) {
      for (const pane of panesOf(tab.root)) {
        const info = view.panes[pane]
        const row = byTerm.get(pane)
        if (!info?.agent || !row) continue
        rows.push({
          key: `terminal:${pane}`,
          kind: 'terminal',
          label: row.label,
          agent: info.agent,
          phase: phaseOf(info.need),
          secs: info.since_secs,
          startedBy: say('term_in_your_terminals', { space: spaceTitle(space) }),
          purpose: '',
          where: shortPath(info.cwd, home),
          space: space.id,
          tab: tab.id,
          pane,
        })
      }
    }
  }
  const infos = new Map((view.helpers ?? []).map((h) => [h.name, h]))
  for (const group of helperGroups(view.helpers ?? [])) {
    for (const r of group.rows) {
      const info = infos.get(r.name)
      rows.push({
        key: `helper:${r.name}`,
        kind: 'helper',
        label: r.label,
        agent: info?.agent ?? '',
        phase: phaseOf(r.need),
        secs: info?.since_secs ?? r.secs,
        startedBy: group.title,
        purpose: r.purpose,
        where: shortPath(r.cwd, home),
        pane: r.name,
      })
    }
  }
  const waitingFirst = (a: FleetRow, b: FleetRow) => b.secs - a.secs
  const recentFirst = (a: FleetRow, b: FleetRow) => a.secs - b.secs
  const counts: Record<Phase, number> = { needs: 0, working: 0, unread: 0, finished: 0, idle: 0, ended: 0 }
  for (const r of rows) counts[r.phase]++
  const sections = ORDER.map((phase) => ({
    phase,
    title: TITLE[phase],
    rows: rows.filter((r) => r.phase === phase).sort(phase === 'needs' || phase === 'working' ? waitingFirst : recentFirst),
  })).filter((s) => s.rows.length > 0)
  return { rows, sections, counts, reachable: view.reachable }
}

/** The line at the head of the place: what the fleet is doing, in a sentence. */
export function headline(f: Fleet): string {
  // Silence is not calm when the host that would speak is not answering.
  if (!f.reachable && f.rows.length === 0) return say('term_fleet_blind')
  if (f.rows.length === 0) return say('term_fleet_quiet')
  const bits: string[] = []
  if (f.counts.needs > 0) bits.push(sayN('term_need_you', f.counts.needs))
  if (f.counts.working > 0) bits.push(say('term_n_working', { n: f.counts.working }))
  if (f.counts.unread > 0) bits.push(say('term_n_unread', { n: f.counts.unread }))
  if (f.counts.finished > 0) bits.push(say('term_n_finished', { n: f.counts.finished }))
  const rest = f.counts.idle + f.counts.ended
  if (rest > 0) bits.push(say('term_n_idle', { n: rest }))
  return `${bits.join(', ')}.`
}

/** What the tooltip of a row says, whole: its long fields are cut off by the row. */
export function rowTip(r: FleetRow): string {
  const open = r.kind === 'helper' ? say('term_click_watch') : say('term_click_go')
  return [`${agentLook(r.agent).name}: ${r.label}`, stateText(r.phase, r.secs), r.startedBy, r.purpose ? say('term_for_purpose', { purpose: r.purpose }) : '', r.where, open].filter(Boolean).join('\n')
}

export interface FleetHandlers {
  open(row: FleetRow): void
  newTerminal(): void
  openTasks(): void
  openTests(): void
}

function el<K extends keyof HTMLElementTagNameMap>(doc: Document, tag: K, className = '', text = ''): HTMLElementTagNameMap[K] {
  const e = doc.createElement(tag)
  if (className) e.className = className
  if (text) e.textContent = text
  return e
}

function markFor(doc: Document, phase: Phase): HTMLElement {
  const mark = el(doc, 'span', 'mark')
  if (phase === 'working') mark.append(el(doc, 'span', 'spin'))
  else if (phase === 'needs') mark.append(el(doc, 'span', 'alert', '!'))
  else if (phase === 'unread') mark.append(el(doc, 'span', 'dash'))
  else mark.append(el(doc, 'span', 'ring'))
  mark.setAttribute('aria-hidden', 'true')
  return mark
}

/** Paints the place. `view` is read for the browser test line only. */
export function drawFleet(doc: Document, root: HTMLElement, fleet: Fleet, view: View, handlers: FleetHandlers): void {
  const parts: HTMLElement[] = []
  parts.push(el(doc, 'h2', '', say('term_overview')))
  const head = el(doc, 'p', fleet.rows.length === 0 ? 'fleet-head calm' : 'fleet-head', headline(fleet))
  head.setAttribute('role', 'status')
  parts.push(head)

  for (const section of fleet.sections) {
    const wrap = el(doc, 'section', `fleet-section ${section.phase}`)
    const title = el(doc, 'h3', '', section.title)
    title.append(el(doc, 'span', 'count', String(section.rows.length)))
    wrap.append(title)
    const list = el(doc, 'div', 'fleet-list')
    list.setAttribute('role', 'list')
    for (const r of section.rows) {
      const row = el(doc, 'div', `fleet-row ${r.phase}`)
      row.setAttribute('role', 'listitem')
      const button = el(doc, 'div', 'fleet-open')
      button.setAttribute('role', 'button')
      button.tabIndex = 0
      button.dataset.key = r.key
      button.title = rowTip(r)
      button.setAttribute('aria-label', `${agentLook(r.agent).name}: ${r.label}. ${stateText(r.phase, r.secs)}. ${r.startedBy}. ${r.kind === 'helper' ? say('term_watch_it') : say('term_go_to_it')}`)
      const stack = el(doc, 'span', 'stack')
      stack.append(el(doc, 'span', 'name', r.label))
      const sub = [r.startedBy, r.purpose ? say('term_for_what', { purpose: r.purpose }) : '', r.where].filter(Boolean).join(' · ')
      stack.append(el(doc, 'span', 'sub', sub))
      button.append(agentMark(doc, r.agent, r.kind === 'helper'), stack, el(doc, 'span', 'state', stateText(r.phase, r.secs)), markFor(doc, r.phase))
      const go = () => handlers.open(r)
      button.addEventListener('click', go)
      row.append(button)
      list.append(row)
    }
    wrap.append(list)
    parts.push(wrap)
  }

  const tests = lanesLine(view)
  if (tests) {
    const line = el(doc, 'button', 'fleet-link', tests)
    line.type = 'button'
    line.addEventListener('click', handlers.openTests)
    parts.push(line)
  }

  const actions = el(doc, 'div', 'fleet-actions')
  const fresh = el(doc, 'button', '', say('term_open_terminal'))
  fresh.type = 'button'
  fresh.title = say('term_new_terminal_key')
  fresh.addEventListener('click', handlers.newTerminal)
  const tasks = el(doc, 'button', '', say('term_open_tasks'))
  tasks.type = 'button'
  tasks.title = say('term_tasks_hint')
  tasks.addEventListener('click', handlers.openTasks)
  actions.append(fresh, tasks)
  parts.push(actions)
  root.replaceChildren(...parts)
}
