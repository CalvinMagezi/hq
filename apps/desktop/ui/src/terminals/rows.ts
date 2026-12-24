// The rows of the sidebar that only show something and take one click: HQ, the rooms, the agents and the helpers.
// (A floor's row, with its menu, rename and close, is in `page.ts`.)
import { t as say } from '../../../../hq-web/src/strings'
import { agentMark } from './agentmark'
import { agentLook, needWords } from './agents'
import { el as h } from './el'
import { elapsed, type AgentRow, type HelperRow } from './format'
import { icon } from './icons'
import { spendLabel, type DeskSpend } from './spend'
import * as spine from './spine'

const rowAttrs = (key: string) => ({ role: 'button', tabindex: '0', 'data-key': key })

/** A spinner while an agent works, `!` when it waits at a question. */
export function needMark(doc: Document, need: 'working' | 'blocked', cls = 'mark'): HTMLElement {
  const mark = h(doc, 'span', cls, '', { title: need === 'working' ? say('term_agent_here_working') : say('term_agent_here_needs') })
  mark.append(need === 'working' ? h(doc, 'span', 'spin') : h(doc, 'span', 'alert', '!'))
  return mark
}

function stateMark(doc: Document, need: AgentRow['need']): HTMLElement {
  const mark = h(doc, 'span', 'mark')
  if (need === 'working') mark.append(h(doc, 'span', 'spin'))
  else if (need === 'blocked') mark.append(h(doc, 'span', 'alert', '!'))
  else if (need === 'unknown') mark.append(h(doc, 'span', 'dash'))
  else mark.append(h(doc, 'span', 'ring'))
  return mark
}

export function placeRow(doc: Document, entry: spine.Place, on: boolean, waiting: number, open: () => void): HTMLElement {
  const row = h(doc, 'div', on ? 'row on' : 'row', '', { ...rowAttrs(`place:${entry.view}`), title: entry.title })
  // Two-tone marks only the room the person is in.
  row.append(icon(doc, entry.icon, 16, on), h(doc, 'span', 'name', entry.label))
  const count = spine.rowBadge(entry, waiting)
  if (count) {
    row.append(h(doc, 'span', 'badge', count))
    row.title = say('term_entry_waiting', { title: entry.title, n: waiting })
  }
  row.addEventListener('click', open)
  return row
}

/** HQ's own row at the top of the spine: who it is, and whether this computer can reach it. */
export function hqDesk(doc: Document, on: boolean, reachable: boolean, open: () => void): HTMLElement {
  const row = h(doc, 'div', on ? 'hq-desk on' : 'hq-desk', '', { ...rowAttrs('hq'), title: spine.HQ.title })
  const words = h(doc, 'span', 'hq-words')
  words.append(h(doc, 'b', '', 'HQ'), h(doc, 'span', 'hq-line', reachable ? say('term_chief_of_staff') : say('term_out_of_reach')))
  row.append(h(doc, 'span', 'hq-av'), words)
  row.addEventListener('click', open)
  return row
}

export function agentRow(doc: Document, r: AgentRow, on: boolean, open: () => void): HTMLElement {
  const row = h(doc, 'div', on ? 'row on' : 'row', '', rowAttrs(`agent:${r.pane}`))
  row.title = say('term_agent_row_title', { agent: agentLook(r.agent).name, label: r.label, state: needWords(r.need), time: elapsed(r.secs) })
  // The state is a drawing (spinner, ring, !): a screen reader gets it in words.
  row.setAttribute('aria-label', row.title)
  row.append(agentMark(doc, r.agent, false), h(doc, 'span', 'name', r.label), h(doc, 'span', 'age', elapsed(r.secs)), stateMark(doc, r.need))
  row.addEventListener('click', open)
  return row
}

export function helperRow(doc: Document, r: HelperRow, on: boolean, spend: DeskSpend | undefined, open: () => void): HTMLElement {
  const row = h(doc, 'div', on ? 'row on' : 'row', '', rowAttrs(`helper:${r.name}`))
  const agent = agentLook(r.agent).name
  const state = needWords(r.need)
  const time = elapsed(r.secs)
  row.title = [`${agent}: ${r.label}`, say('term_started_ago', { state, time }), r.harness ? say('term_runs_on', { name: r.harness }) : '', r.purpose ? say('term_for_purpose', { purpose: r.purpose }) : '', r.cwd].filter(Boolean).join('\n')
  row.setAttribute('aria-label', say('term_helper_row_label', { agent, label: r.label, state, time }))
  row.append(agentMark(doc, r.agent, true), h(doc, 'span', 'name', r.label), h(doc, 'span', 'age', [r.harness, spendLabel(spend), time].filter(Boolean).join(' · ')), stateMark(doc, r.need))
  row.addEventListener('click', open)
  return row
}
