// The Browser tests place of the back office. The runner that will fill it with live lanes
// (`browser.*` host methods, one tile per lane with Take over) has not landed, so today it shows what
// the host can already say: terminals and helpers on this computer whose title or starter names a
// browser test tool. That is a guess from words, not a test result, and the panel says so.
import { agentRows, elapsed, helperGroups, spaceTitle } from './format'
import { panesOf } from './tree'
import { engineWord, laneTime, ordered, progress, starter, stateWord, summary } from './lanes'
import type { BrowserLane, PaneInfo, View } from './types'

/** Words that mark a run as a browser test. Matched on whole words, whatever the case. */
const WORDS = /\b(playwright|cypress|webdriver|selenium|puppeteer|e2e|end-to-end|ekyuma)\b/i

export interface TestRun {
  /** Where it lives: one of this window's own terminals, or a helper HQ started. */
  kind: 'terminal' | 'helper'
  /** The pane id (a terminal) or the helper's name. */
  pane: string
  label: string
  need: PaneInfo['need']
  secs: number
  /** For a terminal: where to take the window to show it. */
  space?: string
  tab?: string
}

/** Whether what a pane says about itself names a browser test tool. Only words the pane or its
 * starter chose are read: never its folder, which would flag every agent working in a repo that
 * has tests. The text is somebody else's, so it is matched and never shown as markup. */
export function looksLikeBrowserTest(info: Pick<PaneInfo, 'title' | 'meta'>): boolean {
  const meta = info.meta ?? {}
  return [info.title, meta.label, meta.purpose, meta.command].some((t) => typeof t === 'string' && WORDS.test(t))
}

/** The panes that look like browser tests, longest running first. */
export function testRuns(view: View): TestRun[] {
  const runs: TestRun[] = []
  const agents = new Map(agentRows(view).map((r) => [r.pane, r]))
  for (const space of view.layout.spaces) {
    for (const tab of space.tabs) {
      for (const pane of panesOf(tab.root)) {
        const info = view.panes[pane]
        if (!info || !looksLikeBrowserTest(info)) continue
        runs.push({
          kind: 'terminal',
          pane,
          label: `${spaceTitle(space)}: ${info.title.trim() || 'terminal'}`,
          need: info.need,
          secs: agents.get(pane)?.secs ?? info.since_secs,
          space: space.id,
          tab: tab.id,
        })
      }
    }
  }
  const named = new Map((view.helpers ?? []).map((h) => [h.name, h]))
  for (const group of helperGroups(view.helpers ?? [])) {
    for (const row of group.rows) {
      const info = named.get(row.name)
      if (!info || !looksLikeBrowserTest(info)) continue
      runs.push({ kind: 'helper', pane: row.name, label: row.label, need: row.need, secs: row.secs })
    }
  }
  return runs.sort((a, b) => b.secs - a.secs)
}

/** The one line at the head of the panel. */
export function headline(runs: TestRun[]): string {
  if (runs.length === 0) return 'Nothing on this computer looks like a browser test right now.'
  const waiting = runs.filter((r) => r.need === 'blocked').length
  const base = runs.length === 1 ? '1 run looks like a browser test.' : `${runs.length} runs look like browser tests.`
  return waiting > 0 ? `${base} ${waiting} waiting for you.` : base
}

/** What the person can paste into Chat to get HQ started on it. */
export function askText(runs: TestRun[]): string {
  const seen = runs.length === 0 ? 'Nothing on my Mac looks like a browser test run right now.' : `${headline(runs)}`
  return `${seen} Please run the browser tests for the app I am working on, in the background, and tell me when they finish and what failed.`
}

export interface TestsHandlers {
  open(run: TestRun): void
  /** A lane's own terminal or helper, when it has one. */
  openLane(lane: BrowserLane): void
  copy(text: string): void
  ask(): void
  newTerminal(): void
}

function el<K extends keyof HTMLElementTagNameMap>(doc: Document, tag: K, className = '', text = ''): HTMLElementTagNameMap[K] {
  const e = doc.createElement(tag)
  if (className) e.className = className
  if (text) e.textContent = text
  return e
}

function laneRow(doc: Document, lane: BrowserLane, nowSecs: number, handlers: TestsHandlers): HTMLElement {
  const row = el(doc, 'div', `lane-row ${lane.state}`)
  row.setAttribute('role', 'listitem')
  const main = el(doc, 'div', 'lane-main')
  const mark = el(doc, 'span', 'mark')
  mark.setAttribute('aria-hidden', 'true')
  if (lane.state === 'starting' || lane.state === 'running') mark.append(el(doc, 'span', 'spin'))
  else if (lane.state === 'waiting' || lane.state === 'failed') mark.append(el(doc, 'span', 'alert', '!'))
  else mark.append(el(doc, 'span', 'ring'))
  const stack = el(doc, 'span', 'stack')
  stack.append(el(doc, 'span', 'name', lane.title || lane.target || lane.id))
  const sub = [engineWord(lane), lane.target, starter(lane), progress(lane)].filter(Boolean).join(' · ')
  stack.append(el(doc, 'span', 'sub', sub))
  if (lane.step) stack.append(el(doc, 'span', 'sub step', lane.step))
  const time = laneTime(lane, nowSecs)
  main.append(mark, stack, el(doc, 'span', 'state', time ? `${stateWord(lane.state)}, ${time}` : stateWord(lane.state)))
  if (lane.pane) {
    main.setAttribute('role', 'button')
    main.tabIndex = 0
    main.title = 'Click to open the terminal or helper that runs this lane'
    const go = () => handlers.openLane(lane)
    main.addEventListener('click', go)
    main.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault()
        e.stopPropagation()
        go()
      }
    })
  }
  row.append(main)
  if (lane.trace) {
    const copy = el(doc, 'button', 'lane-copy', 'Copy trace path')
    copy.type = 'button'
    copy.title = lane.trace
    copy.addEventListener('click', () => handlers.copy(lane.trace as string))
    row.append(copy)
  }
  return row
}

/** Draws the panel. Everything a pane or a lane said goes in with `textContent`. */
export function drawTests(doc: Document, root: HTMLElement, runs: TestRun[], lanes: BrowserLane[], nowSecs: number, handlers: TestsHandlers): void {
  const parts: HTMLElement[] = []
  parts.push(el(doc, 'h2', '', 'Browser tests'))
  const live = lanes.length > 0
  const lead = el(doc, 'p', 'tests-head', live ? `${summary(lanes)}.` : headline(runs))
  lead.setAttribute('role', 'status')
  parts.push(lead)

  if (live) {
    parts.push(el(doc, 'h3', '', 'Lanes'))
    const list = el(doc, 'div', 'tests-list lanes')
    list.setAttribute('role', 'list')
    for (const lane of ordered(lanes)) list.append(laneRow(doc, lane, nowSecs, handlers))
    parts.push(list)
    if (runs.length > 0) {
      parts.push(el(doc, 'h3', '', 'Terminals and helpers that look like browser tests (a guess from words)'))
    }
  }

  if (runs.length > 0) {
    const list = el(doc, 'div', 'tests-list')
    for (const run of runs) {
      const row = el(doc, 'div', 'row')
      row.setAttribute('role', 'button')
      row.tabIndex = 0
      const mark = el(doc, 'span', 'mark')
      if (run.need === 'working') mark.append(el(doc, 'span', 'spin'))
      else if (run.need === 'blocked') mark.append(el(doc, 'span', 'alert', '!'))
      else mark.append(el(doc, 'span', 'ring'))
      row.append(el(doc, 'span', run.kind === 'helper' ? 'crab helper' : 'crab'), el(doc, 'span', 'name', run.label), el(doc, 'span', 'age', elapsed(run.secs)), mark)
      row.title = run.kind === 'helper' ? 'A helper HQ started. Click to watch it.' : 'One of your terminals. Click to go to it.'
      row.addEventListener('click', () => handlers.open(run))
      row.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          e.stopPropagation()
          handlers.open(run)
        }
      })
      list.append(row)
    }
    parts.push(list)
  }

  const what = el(doc, 'div', 'tests-what')
  if (live) {
    what.append(el(doc, 'p', '', 'Each lane is a browser run on this computer. It appears when its runner starts and stays a day after it ends. A trace is a folder on this computer.'))
  } else {
    what.append(
      el(doc, 'h3', '', 'What this place shows today'),
      el(doc, 'p', '', 'No browser lane is running, so the list above (if any) comes from this computer’s terminals and helpers: a run is listed when its title or what started it names Playwright, Cypress, Selenium, Puppeteer, e2e or Ekyuma. It is a guess from words, not a test result.'),
      el(doc, 'h3', '', 'What it will show'),
      el(doc, 'p', '', 'One row per browser lane, with its engine, target, step and how it ended, and the terminal or helper that drives it. A lane shows here as soon as its runner starts one.'),
    )
  }
  parts.push(what)

  const actions = el(doc, 'div', 'tests-actions')
  const ask = el(doc, 'button', 'primary', 'Ask HQ to run them')
  ask.type = 'button'
  ask.title = 'Copies a request and opens Chat; paste it there'
  ask.addEventListener('click', handlers.ask)
  const fresh = el(doc, 'button', '', 'Open a terminal')
  fresh.type = 'button'
  fresh.title = 'Cmd T'
  fresh.addEventListener('click', handlers.newTerminal)
  actions.append(ask, fresh)
  parts.push(actions)
  root.replaceChildren(...parts)
}
