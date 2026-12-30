// The Terminals window. Everything the host, a folder or a terminal says goes into the page with
// textContent, never as markup.
import { t as say, tn as sayN } from '../../../../hq-web/src/strings'
import { errorLine, plainError } from '../plainError'
import { fillStrings } from '../htmlStrings'
import type { Backend } from './api'
import { crowded } from './crowd'
import { createAskPanel } from './askhq'
import { el as h } from './el'
import { agentRows, agentsText, branchTip, listsKey, clock, distance, showsBranch, untilNextMinute, spaceNeed, dotColor, elapsed, folderName, groups, helperGroups, initial, shellQuote, spaceTitle, tabLabel, tabNeed, workingText, type AgentRow, type HelperRow } from './format'
import { askText, drawTests, testRuns, type TestRun } from './browsertests'
import { drawFleet, fleetOf, type FleetRow } from './fleet'
import { AwayWatch, isShiftKey, type ShiftDesk } from './shift'
import { ShiftPanel } from './shiftview'
import { HOST_DOWN_ACTION, HOST_DOWN_WORDS, HOST_STARTING, nextHostState, type HostState } from './hoststate'
import { icon } from './icons'
import { UsageWatch } from './usage'
import { UsageChip } from './usagechip'
import { actionForKey, drawMods, paintTheme, spaceFor, xtermTheme } from './mods'
import * as spine from './spine'
import { agentMark } from './agentmark'
import { layoutCommand, nextPane, paneArrangeItems, tabArrangeItems } from './commands'
import { Dividers, place } from './dividers'
import { Maximized } from './maximize'
import { ContextMenu, guardedClose, type MenuItem } from './menu'
import { createOpenFolder } from './openfolder'
import { renameIn } from './rename'
import { agentRow, helperRow, hqDesk, needMark, placeRow } from './rows'
import { SidebarView } from './sidebarview'
import { endDeskCopy, floorLine, paneHeaderData } from './desk'
import { EndDeskDialog } from './enddialog'
import { openNewDesk } from './newdesk'
import { Foot, echoOf } from './foot'
import { closeKeyDoes, installRowKeys, isTerminalInput, isTextField, mayTakeKeyboard } from './keyboard'
import { PaneTerm, changeZoom, setLook } from './pane'
import { scrollToShow } from './inview'
import { visibleOnly } from '../visible'
import { reorderable } from './reorder'
import { spendBySession, type DeskSpend } from './spend'
import { activeSpace, activeTab, panesOf } from './tree'
import type { Action, BrowserLane, ModAction, ModsView, Space, Tab, View } from './types'

/** Remembers how far each list is scrolled, and returns what puts it back after the list was redrawn. */
function scrollOf(...els: HTMLElement[]): () => void {
  const at = els.map((el) => el.scrollTop)
  return () => els.forEach((el, i) => (el.scrollTop = at[i]))
}

/** The longest desk name HQ accepts. */
const ASK_LABEL_CHARS = 80
const POLL_MS = 1500
/** How long a dragged divider rests before the host is told. */
const RATIO_MS = 120
/** One look in this many also reads the mods folder. */
const MODS_EVERY = 4
/** Desk spend is read from HQ every this many looks (about 30 s): money moves slowly. */
const SPEND_EVERY = 20
/** Terminals of other tabs kept attached and out of sight. Each holds its scrollback in memory. */
const KEEP_HIDDEN = 8

export function startPage(backend: Backend, doc: Document = document): { stop(): void } {
  fillStrings(doc)
  const $ = <T extends HTMLElement>(id: string) => doc.getElementById(id) as T
  const hqEl = $('hq-views')
  const sideEl = $('side')
  const spacesEl = $('spaces')
  const agentsEl = $('agents')
  const helpersEl = $('helpers')
  const helpersBlock = $('helpers-block')
  const tabsEl = $('tabs')
  const floorHeadEl = $('floor-head')
  const floorDotEl = $('floor-dot')
  const floorNameEl = $('floor-name')
  const floorMetaEl = $('floor-meta')
  const stepOutBtn = $<HTMLButtonElement>('step-out')
  const stage = $('stage')
  const endDialog = new EndDeskDialog(doc, stage)
  const helperView = $('helper-view')
  const hvBody = $('hv-body')
  const hvTake = $<HTMLButtonElement>('hv-take')
  const empty = $('empty')
  const foot = new Foot($('side-foot'))
  const modsEl = $('mods')
  const appEl = $('app')
  const roomsEl = $('rooms')
  const waitingEl = $<HTMLButtonElement>('sig-waiting')
  const testsEl = $('tests-view')
  const fleetEl = $('fleet-view')
  const shiftEl = $('shift-view')
  const clockEl = $<HTMLButtonElement>('clock')
  const usageEl = $('sig-usage')

  let view: View | undefined
  const terms = new Map<string, PaneTerm>()
  /** When each pane was last on screen. */
  const used = new Map<string, number>()
  const dividers = new Dividers(stage, dragRatio)
  /** The helper being looked at, over the stage. */
  let watched: { name: string; term: PaneTerm } | undefined
  let lastSide = ''
  /** How many things the web app says wait for the person: the number on the Needs you row. */
  let webWaiting = 0
  /** The space whose row was last brought into view. */
  let shownSpace: string | undefined
  /** What the shell's stage shows: `terminals`, `hub` or `web:/…`. */
  let current = 'terminals'
  /** One of this page's panels (Overview, Browser tests) is over the terminals: not a view of the
   * shell. `panel` says which; it keeps its last value while none is on. */
  let tests = false
  let panel: spine.Panel = 'fleet'
  /** Set while this page itself brings the terminals in front to show that panel, so the shell's
   * word that the terminals are showing is not taken for the person asking for a terminal. */
  let expectOwn = false
  /** Where the person was before going to HQ, so Go to HQ can take them back. */
  let beforeHq = 'terminals'
  let lastTests = ''
  let lastFleet = ''
  let lastTabs = ''
  let busy = false
  let stopped = false
  let keysPressed = 0
  let idleFolded = localStorage.getItem('hq.idle-folded') === '1'
  const unlisteners: Array<() => void> = []
  /** Settles when the terminal host runs (or could not be started, which the foot says). */
  let hostSettled = false
  const hostReady: Promise<void> = backend
    .start()
    .catch((e) => {
      foot.fail('press', errorLine(e))
    })
    .then(() => {
      hostSettled = true
    })

  // ---- the spine and the signal bar ---------------------------------------------------------
  const where = (): string => spine.whereIs(current, tests ? panel : null)

  /** How many desks wait at a question, on this computer. */
  function waiting(v: View): number {
    return agentRows(v).filter((r) => r.need === 'blocked').length + (v.helpers ?? []).filter((h) => h.need === 'blocked').length
  }

  /** The amber count in the signal bar: everything waiting, the helpers here and what HQ holds. It opens the Inbox. */
  function drawWaiting(): void {
    const n = Math.max(webWaiting, view ? waiting(view) : 0)
    waitingEl.hidden = n === 0
    waitingEl.textContent = say('term_waiting_n', { n })
    waitingEl.title = say('term_open_inbox_key')
  }

  /** What follows from another place being on show: the spine lights it. */
  function placeChanged(): void {
    const here = where()
    if (spine.placeOf(here) !== spine.HQ) beforeHq = here
    lastSide = ''
    if (view) drawSide(view)
    drawRooms()
  }

  /** Shows or hides a panel (`which` defaults to the one last shown). Callers follow with `placeChanged`. */
  function setTests(on: boolean, which: spine.Panel = panel): void {
    tests = on
    if (on) releaseKeys()
    panel = which
    testsEl.hidden = !(on && which === 'tests')
    fleetEl.hidden = !(on && which === 'fleet')
    shiftEl.hidden = !(on && which === 'shift')
    lastTests = ''
    lastFleet = ''
    if (on && view) paintPanel(view)
  }

  /** Takes the keyboard off a terminal that is about to be hidden (a panel, or another view, covers it). The sidebar
   * does not take focus when it is clicked, so otherwise what is typed next goes to a shell nobody can see. */
  function releaseKeys(): void {
    const a = doc.activeElement
    if (isTerminalInput(a)) (a as HTMLElement).blur()
  }

  function closeTests(): void {
    if (!tests) return
    setTests(false)
    placeChanged()
    markFocus()
  }

  /** Takes the window to a place: HQ, the floors or a room. */
  async function goTo(target: string): Promise<void> {
    try {
      if (target === 'tests' || target === 'fleet' || target === 'shift') {
        closeHelper()
        if (current !== 'terminals') {
          expectOwn = true
          await toTerminals()
          setTimeout(() => (expectOwn = false), 500)
        }
        setTests(true, target)
        placeChanged()
        return
      }
      if (target === 'terminals') {
        closeHelper()
        const wasTests = tests
        setTests(false)
        await toTerminals()
        placeChanged()
        if (wasTests) markFocus()
        return
      }
      await backend.show(target)
    } catch (e) {
      foot.fail('press', errorLine(e))
    }
  }

  function paintPanel(v: View): void {
    if (panel === 'fleet') paintFleet(v)
    else if (panel === 'tests') paintTests(v)
  }

  /** Opens a desk from the Shift report: its local pane when running here, else the Map view. */
  async function openShiftDesk(desk: ShiftDesk): Promise<void> {
    const row = view ? fleetOf(view).rows.find((r) => r.pane === desk.sessionId) : undefined
    if (row && view) return openRun(row, view)
    await goTo('fleet')
  }

  const away = new AwayWatch(localStorage, Date.now())
  const shift = new ShiftPanel(shiftEl, backend, away, {
    bringUp: () => goTo('shift'),
    watchPerson: () => {
      const typed = keysPressed
      return () => keysPressed === typed && !endDialog.isOpen && !doc.querySelector('.nd-backdrop') && !watched && current === 'terminals'
    },
    stopped: () => stopped,
    handlers: {
      openDesk: (desk) => void openShiftDesk(desk),
      answer: () => void goTo('web:/inbox'),
    },
  })

  /** Redraws a panel only when its words changed, and gives the keyboard back to the row that had it
   * (a poll must not take it away). Times are compared as the person reads them, not in seconds. */
  function repaint(root: HTMLElement, draw: () => void): void {
    const back = rowFocusOf(root)
    draw()
    back()
  }

  /** Notes which row of `root` has the keyboard; the returned function gives it back once the rows are drawn anew. */
  function rowFocusOf(root: HTMLElement): () => void {
    const had = root.contains(doc.activeElement) ? (doc.activeElement as HTMLElement).dataset.key : undefined
    return () => {
      if (had) root.querySelector<HTMLElement>(`[data-key="${CSS.escape(had)}"]`)?.focus({ preventScroll: true })
    }
  }

  function paintFleet(v: View): void {
    const fleet = fleetOf(v)
    const key = JSON.stringify([fleet.rows.map((r) => [r.key, r.label, r.phase, elapsed(r.secs), r.startedBy, r.purpose, r.where]), v.lanes?.map((l) => [l.id, l.state]) ?? []])
    if (key === lastFleet) return
    lastFleet = key
    repaint(fleetEl, () =>
      drawFleet(doc, fleetEl, fleet, v, {
        open: (row) => void openRun(row, v),
        newTerminal: () => {
          closeTests()
          if (view && view.layout.spaces.length > 0) run('new_tab')
          else newFolder.open()
        },
        openTasks: () => void goTo('web:/tasks'),
        openTests: () => void goTo('tests'),
      }),
    )
  }

  function paintTests(v: View): void {
    const runs = testRuns(v)
    const lanes = v.lanes ?? []
    const nowSecs = Math.floor(Date.now() / 1000)
    const key = JSON.stringify([runs.map((r) => ({ ...r, secs: elapsed(r.secs) })), lanes, Math.floor(nowSecs / 60)])
    if (key === lastTests) return
    lastTests = key
    drawTests(doc, testsEl, runs, lanes, nowSecs, {
      open: (run) => void openRun(run, v),
      openLane: (lane) => void openLane(lane, v),
      copy: (text) => void copy(text),
      ask: () => void askAboutTests(runs),
      newTerminal: () => {
        closeTests()
        if (view && view.layout.spaces.length > 0) run('new_tab')
        else newFolder.open()
      },
    })
  }

  /** Takes the window to a terminal, or opens a helper's live view, whichever `r` names. */
  async function openRun(r: { kind: 'terminal' | 'helper'; pane: string; space?: string; tab?: string }, v: View): Promise<void> {
    if (r.kind === 'terminal') return act({ type: 'focus', pane: r.pane })
    for (const g of helperGroups(v.helpers ?? [])) {
      const row = g.rows.find((x) => x.name === r.pane)
      if (row) return watchHelper(row, g.title)
    }
  }

  /** A lane's own terminal or helper, found among the agents on this computer. */
  async function openLane(lane: BrowserLane, v: View): Promise<void> {
    const name = (lane.pane ?? '').replace(/^h:/, '')
    const row: FleetRow | undefined = fleetOf(v).rows.find((r) => r.pane === name)
    if (row) return openRun(row, v)
    foot.fail('press', say('term_lane_gone'))
  }

  /** Copies the request and opens Chat, where it is pasted: this window has no way to type into HQ's
   * chat itself. */
  async function askAboutTests(runs: TestRun[]): Promise<void> {
    try {
      await navigator.clipboard.writeText(askText(runs))
      foot.say(say('term_copied_for_hq'))
    } catch {
      foot.fail('press', say('term_copy_request_failed'))
    }
    await backend.show('web:/chat').catch((e) => foot.fail('press', errorLine(e)))
  }

  // ---- doing things --------------------------------------------------------------------------
  /** Brings the terminals back in front when a view of HQ covers them. */
  async function toTerminals(): Promise<void> {
    if (current === 'terminals') return
    current = 'terminals'
    lastSide = ''
    await backend.show('terminals').catch(() => undefined)
  }

  function closeHelper(): void {
    if (!watched) return
    watched.term.dispose()
    watched = undefined
    helperView.hidden = true
    hvBody.replaceChildren()
    markFocus()
  }

  /** Looks at a helper's terminal as it is now. It is read only until the person takes it over. */
  async function watchHelper(r: HelperRow, starter: string): Promise<void> {
    closeTests()
    await toTerminals()
    closeHelper()
    const name = r.name
    const term = new PaneTerm(`h:${name}`, backend, { finished: () => undefined, focused: () => undefined }, doc, { watching: true })
    watched = { name, term }
    $('hv-title').textContent = r.label
    $('hv-mark').replaceChildren(agentMark(doc, r.agent, true))
    $('hv-state').textContent = say('term_watching', { starter })
    hvTake.hidden = false
    hvTake.disabled = false
    hvBody.append(term.el)
    place(term.el, { x: 0, y: 0, w: 1, h: 1 })
    helperView.hidden = false
    term.start(hostReady)
  }

  hvTake.addEventListener('click', () => {
    if (!watched) return
    hvTake.hidden = true
    $('hv-state').textContent = say('term_driving_helper')
    watched.term.takeOver()
  })
  $('hv-close').addEventListener('click', closeHelper)
  doc.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && watched && !helperView.hidden && hvTake.hidden === false) closeHelper()
  })

  /** Applies an edit to the layout and takes the window to the terminals to show it. `stay` is for what happens by
   * itself (a shell ended): the person is wherever they were (Overview, a helper's view, HQ's own pages) and is not
   * moved. */
  async function act(action: Action, opts: { stay?: boolean } = {}): Promise<void> {
    if (!opts.stay) {
      closeHelper()
      closeTests()
    }
    try {
      if (!opts.stay) await toTerminals()
      show(await backend.act(action))
      foot.ok('press')
    } catch (e) {
      foot.fail('press', errorLine(e))
    }
  }

  // Ask HQ: a panel docked right of the floor. It sends the pane's own text with a question; nothing is typed into the desk.
  const askPanel = createAskPanel(doc, backend, () => markFocus(), plainError)
  appEl.append(askPanel.el)
  function paneLabel(id: string): string {
    const space = view?.layout.spaces.find((s) => s.tabs.some((t) => panesOf(t.root).includes(id)))
    const tab = space?.tabs.find((t) => panesOf(t.root).includes(id))
    return (tab ? tabLabel(tab, view?.panes[id], space?.folder) : id).slice(0, ASK_LABEL_CHARS)
  }
  function openAsk(pane: string | undefined): void {
    // Read when the question is sent: the pane may have been let go and made again since.
    if (pane && terms.has(pane)) askPanel.open(pane, paneLabel(pane), () => terms.get(pane)?.screenText() ?? '')
  }
  const onAskKey = (e: KeyboardEvent) => {
    if (!e.metaKey || !e.shiftKey || e.altKey || e.ctrlKey || e.key.toLowerCase() !== 'a' || current !== 'terminals') return
    e.preventDefault()
    openAsk(focused())
  }
  doc.addEventListener('keydown', onAskKey)
  unlisteners.push(() => doc.removeEventListener('keydown', onAskKey))

  const focused = (): string | undefined => activeTab(activeSpace(view?.layout ?? { spaces: [] }))?.focus

  function focusPane(pane: string): void {
    if (focused() === pane) return
    const tab = activeTab(activeSpace(view?.layout ?? { spaces: [] }))
    if (tab) tab.focus = pane
    // With one pane full size, the focus moving is another pane to draw.
    if (view && tab && maximized.of(tab).hiding) drawStage(view, true)
    else markFocus()
    void act({ type: 'focus', pane })
  }

  const maximized = new Maximized()
  function toggleMaximized(pane: string): void {
    const tab = activeTab(activeSpace(view?.layout ?? { spaces: [] }))
    if (!view || !tab) return
    focusPane(pane)
    maximized.toggle(tab)
    drawStage(view, true)
  }

  /** Opens the centred confirmation modal before ending a pane that runs an agent. */
  function confirmEndPane(pane: string, agent: AgentRow): void {
    if (endDialog.isOpen) return
    releaseKeys()
    const copy = endDeskCopy(agent.label, agent.agent)
    endDialog.open(
      copy.title,
      copy.body,
      {
        onEnd: () => void act({ type: 'close_pane', pane }),
        // Deferred so the Enter or Escape key cycle finishes before xterm regains focus.
        onCancel: () => setTimeout(markFocus, 0),
      },
      () => backend.changes(pane),
    )
  }

  /** Cmd W. Over a panel or a helper's view it puts that away, as it does for any panel on a Mac: the shell it
   * would close is hidden beneath and nobody chose it. On a pane with an agent it opens the End desk modal. */
  function closePaneKey(pane: string): void {
    if (endDialog.isOpen) return
    const agent = view ? agentRows(view).find((r) => r.pane === pane) : undefined
    const does = closeKeyDoes({ helperOpen: !!watched && !helperView.hidden, panelOpen: tests, hasAgent: !!agent })
    if (does === 'helper') return closeHelper()
    if (does === 'panel') return closeTests()
    if (does === 'ask' && agent) return confirmEndPane(pane, agent)
    void act({ type: 'close_pane', pane })
  }

  let deskForm: { close(): void } | undefined
  function openDesk(target: Space): void {
    deskForm?.close()
    deskForm = openNewDesk(doc, {
      host: stage,
      space: target,
      branch: view?.git[target.id]?.branch ?? null,
      agents: view?.agents ?? [],
      submit: async (action) => {
        const next = await backend.act(action)
        closeHelper()
        closeTests()
        await toTerminals()
        show(next)
      },
      failed: (why) => foot.fail('press', why),
      onClose: () => {
        deskForm = undefined
        markFocus()
      },
    })
  }

  function run(command: string): void {
    // A question or the New helper form is over the terminals: a menu key must not change what is beneath it. Cmd W
    // puts it away.
    if (endDialog.isOpen || deskForm) {
      if (command !== 'close_pane') return
      if (deskForm) deskForm.close()
      else endDialog.keep()
      return
    }
    const layout = view?.layout
    const space = layout && activeSpace(layout)
    const tab = activeTab(space)
    // The View menu's zoom keys: the menu takes them before the page can see the keys themselves.
    if (command === 'zoom_in') return changeZoom(1)
    if (command === 'zoom_out') return changeZoom(-1)
    if (command === 'zoom_reset') return changeZoom(0)
    if (command === 'new_space') return newFolder.open()
    if (command === 'toggle_sidebar') return sidebar.toggle()
    if (command === 'show_hq') return void goTo(spine.hqToggle(where(), beforeHq))
    if (command === 'step_out') return void goTo(spine.HQ.view)
    if (!space || !tab) return
    const pane = tab.focus
    if (command === 'rename_tab') {
      tabsEl.querySelector<HTMLElement>('.tab.on .label')?.dispatchEvent(new MouseEvent('dblclick'))
      return
    }
    if (command === 'rename_space') {
      spacesEl.querySelector<HTMLElement>('.row.on .name')?.dispatchEvent(new MouseEvent('dblclick'))
      return
    }
    if (command === 'close_pane') return closePaneKey(pane)
    if (command === 'clear_scrollback') {
      // Cmd K, which the menu takes before the terminal can. A terminal under a panel or a helper's view is left alone.
      if (!tests && (!watched || helperView.hidden)) terms.get(pane)?.clearScrollback()
      return
    }
    if (command === 'maximize_pane') {
      if (!tests && (!watched || helperView.hidden)) toggleMaximized(pane)
      return
    }
    if (command === 'next_pane' || command === 'prev_pane') {
      const next = nextPane(tab, command === 'next_pane')
      if (next) focusPane(next)
      return
    }
    const edit = layoutCommand(command, layout)
    if (edit) void act(edit)
  }

  // ---- desktop mods --------------------------------------------------------------------------
  let mods: ModsView = { rows: [], theme: null, actions: [], too_many: false }
  let lastMods = ''
  let lastTheme = 'null'

  function showMods(next: ModsView): void {
    const key = JSON.stringify(next)
    if (key === lastMods) return
    lastMods = key
    mods = next
    drawMods(doc, modsEl, next, {
      set: (id, on) => void backend.setMod(id, on).then(showMods).catch((e) => foot.fail('press', errorLine(e))),
      run: (a) => void runMod(a),
    })
    const theme = JSON.stringify(next.theme)
    if (theme === lastTheme) return
    lastTheme = theme
    paintTheme(doc, next.theme)
    setLook(next.theme ? { theme: xtermTheme(next.theme), fontSize: next.theme.font_size } : null)
    for (const t of terms.values()) t.applyLook()
  }

  /** A mod's button or key: types its command, as if the owner typed it, in the terminal it names. */
  async function runMod(a: ModAction): Promise<void> {
    const line = a.run + '\r'
    try {
      await toTerminals()
      if (a.in !== 'this_pane') {
        const now = view ?? (await backend.view())
        const space = a.in === 'new_tab' ? spaceFor(now, a.folder) : undefined
        show(await backend.act(space ? { type: 'new_tab', space: space.id } : { type: 'new_space', folder: a.folder }))
      }
      const pane = focused()
      const t = pane ? terms.get(pane) : undefined
      if (!t) throw new Error(say('term_no_terminal', { label: a.label }))
      t.typeIn(line)
      t.focus()
    } catch (e) {
      foot.fail('press', errorLine(e))
    }
  }

  // Captured before the terminal sees it, so a mod's key works whatever has focus.
  const onModKey = (e: KeyboardEvent) => {
    if (endDialog.isOpen) return
    // Not while a name, the folder or the find bar is being typed: Cmd Shift Left there selects text.
    if (isTextField(e.target as Element | null)) return
    if (isShiftKey(e)) {
      e.preventDefault()
      e.stopPropagation()
      void shift.open()
      return
    }
    const a = actionForKey(e, mods.actions)
    if (!a) return
    e.preventDefault()
    e.stopPropagation()
    void runMod(a)
  }
  doc.addEventListener('keydown', onModKey, true)
  unlisteners.push(installRowKeys(doc))

  // ---- drawing -------------------------------------------------------------------------------
  /** How many views have been drawn, so a slow look can tell an edit overtook it. */
  let shown = 0
  /** Draws `next`. `asked` is false for a timed look, as in `markFocus`. */
  function show(next: View, asked = true): void {
    shown += 1
    view = next
    drawSide(next)
    drawFloorHead(next)
    drawTabs(next)
    drawStage(next, asked)
    drawStatus()
    if (tests) paintPanel(next)
  }

  let lastFloorHead = ''
  function drawFloorHead(v: View): void {
    const space = activeSpace(v.layout)
    const tab = activeTab(space)
    if (!space || !tab) {
      floorHeadEl.hidden = true
      lastFloorHead = ''
      return
    }
    const title = spaceTitle(space)
    const meta = floorLine(tab.root, space.tabs.reduce((n, t) => n + panesOf(t.root).length, 0))
    const key = `${space.id}\0${title}\0${meta}`
    if (key === lastFloorHead) return
    lastFloorHead = key
    floorHeadEl.hidden = false
    floorDotEl.textContent = initial(title)
    floorDotEl.style.background = dotColor(space.id)
    floorNameEl.textContent = title
    floorMetaEl.textContent = meta
  }

  function spaceRow(space: Space, on: boolean, v: View, shared: string[] | undefined, rows: AgentRow[]): HTMLElement {
    const need = spaceNeed(rows, space.id)
    const here = rows.filter((r) => r.space === space.id).length
    const git = v.git[space.id]
    const title = spaceTitle(space)
    const tip = [title === folderName(space.folder) ? space.folder : `${title}: ${space.folder}`, branchTip(git), shared ? say('term_shared_folder', { n: shared.length, names: shared.join(', ') }) : '', say('term_rename_hint_name')].filter(Boolean).join('\n')
    const row = h(doc, 'div', on ? 'row on' : 'row', '', { role: 'button', tabindex: '0', 'data-space': space.id, 'data-key': `space:${space.id}`, title: tip })
    const dot = h(doc, 'span', 'dot', initial(title))
    dot.style.background = dotColor(space.id)
    const nameEl = h(doc, 'span', 'name', title)
    nameEl.addEventListener('dblclick', (e) => {
      e.stopPropagation()
      renameIn(doc, nameEl, title, (name) => void act({ type: 'rename_space', space: space.id, name }), markFocus)
    })
    const line = h(doc, 'span', 'line')
    line.append(nameEl)
    const stack = h(doc, 'span', 'stack')
    stack.append(line)
    // The name keeps the first line to itself: everything else about the floor sits under it.
    const sub = h(doc, 'span', 'sub')
    if (git?.branch && showsBranch(git, !!shared)) sub.append(icon(doc, 'branch', 11), h(doc, 'span', 'branch', git.branch))
    const dist = distance(git)
    if (dist) sub.append(h(doc, 'span', 'dist', dist))
    // Only a hint: two agents in one folder is often on purpose. The tooltip says who.
    if (shared) sub.append(h(doc, 'span', 'crowd', sayN('term_agents', shared.length)))
    if (shared) row.classList.add('crowded')
    if (sub.childNodes.length > 0) stack.append(sub)
    row.append(dot, stack)
    if (need) row.append(needMark(doc, need, 'mark space'))
    const addDesk = h(doc, 'button', 'add-desk', '', { type: 'button', title: say('term_new_helper_floor'), 'aria-label': say('term_new_helper_on', { title }) })
    addDesk.append(icon(doc, 'plus', 11))
    addDesk.addEventListener('click', (e) => {
      e.stopPropagation()
      openDesk(space)
    })
    row.append(addDesk)
    const close = h(doc, 'button', 'close', '', { title: say('term_close_space'), 'aria-label': say('term_close_space') })
    close.append(icon(doc, 'close', 11))
    guardedClose(close, here, () => void act({ type: 'close_space', space: space.id }))
    row.append(close)
    row.addEventListener('contextmenu', (e) => {
      e.preventDefault()
      menu.open(e.clientX, e.clientY, [
        { label: say('term_rename'), run: () => nameEl.dispatchEvent(new MouseEvent('dblclick')) },
        { label: say('term_copy_path'), run: () => void copy(space.folder) },
        { label: say('term_show_in_finder'), run: () => void backend.reveal(space.id).catch((err) => foot.fail('press', errorLine(err))) },
        { label: here > 0 ? say('term_close_space_ends', { agents: agentsText(here) }) : say('term_close_space'), run: () => void act({ type: 'close_space', space: space.id }) },
      ])
    })
    row.addEventListener('click', () => {
      // Already the one on show: nothing to do, and the row stays put so a double-click can rename it.
      if (!on || current !== 'terminals' || tests) void act({ type: 'show_space', space: space.id })
    })
    return row
  }

  // Spaces and tabs are dragged to a new place; the page is not redrawn under the pointer meanwhile.
  const dragSpace = reorderable(spacesEl, '.row[data-space]', 'y', (el) => el.dataset.space, (space, to) => void act({ type: 'move_space', space, to }))
  const dragTab = reorderable(tabsEl, '.tab[data-tab]', 'x', (el) => el.dataset.tab, (tab, to) => void act({ type: 'move_tab', tab, to }))

  // The wheel scrolls a long strip of tabs sideways.
  tabsEl.addEventListener(
    'wheel',
    (e) => {
      if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return
      tabsEl.scrollLeft += e.deltaY
      e.preventDefault()
    },
    { passive: false },
  )

  // ---- the right-click menu ------------------------------------------------------------------
  const menu = new ContextMenu(doc)
  /** The right-click menu of a terminal in the strip: rename, move along it, combine it with another, close. */
  function tabMenu(space: Space, t: Tab, label: string, labelEl: HTMLElement, labels: string[]): MenuItem[] {
    const items: MenuItem[] = [{ label: say('term_rename'), run: () => labelEl.dispatchEvent(new MouseEvent('dblclick')) }, ...tabArrangeItems(space, t.id, labels, (a) => void act(a))]
    const agents = view ? agentRows(view).filter((r) => r.tab === t.id) : []
    items.push(
      agents.length === 1 && panesOf(t.root).length === 1
        ? { label: say('term_close_named', { label }), run: () => confirmEndPane(agents[0].pane, agents[0]) }
        : {
            label: agents.length > 0 ? say('term_close_named_ends', { label, agents: agentsText(agents.length) }) : say('term_close_named', { label }),
            run: () => void act({ type: 'close_tab', tab: t.id }),
          },
    )
    return items
  }

  function maximizeItems(pane: string): MenuItem[] {
    const tab = activeTab(activeSpace(view?.layout ?? { spaces: [] }))
    if (!tab || panesOf(tab.root).length < 2) return []
    const label = maximized.of(tab).hiding ? say('term_max_off') : say('term_max_on')
    return [{ label, run: () => toggleMaximized(pane) }]
  }

  // Right-click in a terminal: its own short menu, in place of the web view's (which offers Reload).
  // Paste is the keyboard's job (Cmd V): a page cannot read the clipboard without asking each time.
  stage.addEventListener('contextmenu', (e) => {
    const box = e.target instanceof Element ? e.target.closest<HTMLElement>('.pane') : null
    const t = box ? terms.get(box.dataset.pane ?? '') : undefined
    e.preventDefault()
    if (!t) return
    const selected = t.selection()
    menu.open(e.clientX, e.clientY, [
      ...(selected ? [{ label: say('term_copy'), run: () => void copy(selected) }] : []),
      { label: say('term_select_all'), run: () => t.selectAll() },
      { label: say('term_find_more'), run: () => t.openFind() },
      { label: say('term_clear_scrollback'), run: () => t.clearScrollback() },
      ...maximizeItems(box?.dataset.pane ?? ''),
      ...(view ? paneArrangeItems(view.layout, box?.dataset.pane ?? '', (a) => void act(a)) : []),
    ])
  })
  // A click on the sidebar or the bars is not a reason to leave the terminal: the keyboard stays where it was
  // (it used to drop to nothing, so typing after a click on a section header went nowhere). Fields, the
  // terminals, the find bar and text that can be marked take their own clicks; the click itself still happens.
  const OWN_CLICKS = 'input, textarea, select, .xterm, .find, .end-backdrop, .nd-dialog, .ask-out, .mod-ask ul, #fleet-view, #tests-view, #shift-view'
  const keepFocus = (e: MouseEvent) => {
    const target = e.target
    if (target instanceof Element && !target.closest(OWN_CLICKS)) e.preventDefault()
  }
  doc.addEventListener('mousedown', keepFocus)
  doc.addEventListener('pointerdown', (e) => {
    if (!menu.contains(e.target as Node)) menu.close()
  })
  // Captured: a terminal that has the keyboard swallows Escape before the
  // page sees it. An open menu, or a panel over the terminals (Map, Test lab, the Shift report), takes the key so
  // it closes and does not also reach a shell.
  const onEscapeKey = (e: KeyboardEvent) => {
    if (e.key !== 'Escape') return
    if (menu.isOpen) {
      e.preventDefault()
      e.stopPropagation()
      menu.close()
      return
    }
    // A dialog over the panel answers Escape itself.
    if (tests && !endDialog.isOpen && !deskForm && !isTextField(e.target as Element | null)) {
      e.preventDefault()
      e.stopPropagation()
      closeTests()
    }
  }
  doc.addEventListener('keydown', onEscapeKey, true)
  window.addEventListener('blur', () => menu.close())

  async function copy(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text)
      const short = echoOf(text)
      foot.say(short ? say('term_copied_text', { text: short }) : say('chat_copied'))
    } catch (e) {
      foot.fail('press', say('term_copy_failed', { why: plainError(e) }))
    }
  }

  let lastRooms = ''
  function drawRooms(): void {
    const key = JSON.stringify([where(), webWaiting])
    if (key === lastRooms) return
    lastRooms = key
    const here = spine.placeOf(where())
    repaint(roomsEl, () => roomsEl.replaceChildren(...spine.ROOMS.map((r) => placeRow(doc, r, here?.view === r.view, webWaiting, () => void goTo(r.view)))))
  }

  function drawHelpers(v: View): void {
    const found = helperGroups(v.helpers ?? [])
    helpersBlock.hidden = found.length === 0
    $('helper-count').textContent = found.length > 0 ? String(found.reduce((n, g) => n + g.rows.length, 0)) : ''
    const parts: HTMLElement[] = []
    for (const g of found) {
      parts.push(h(doc, 'div', 'group', g.title))
      for (const r of g.rows) parts.push(helperRow(doc, r, watched?.name === r.name, spend.get(r.name), () => void watchHelper(r, g.title)))
    }
    helpersEl.replaceChildren(...parts)
    sidebar.apply()
  }

  function drawSide(v: View): void {
    const space = activeSpace(v.layout)
    const rows = agentRows(v)
    const crowd = crowded(v)
    // What the person can read in the sidebar; times are shown as minutes (listsKey), so the list is not rebuilt every poll.
    const key = JSON.stringify([v.layout.spaces.map((s) => [s.id, s.name, s.folder, v.git[s.id], crowd.get(s.id), spaceNeed(rows, s.id)]), space?.id, listsKey(rows, v.helpers ?? []), v.reachable, where(), idleFolded, webWaiting])
    // Counted on every look, drawn or not: two misses in a row is what shows the line.
    drawHostState(v.reachable)
    if (key === lastSide) return
    // A name being typed stays: the list is drawn again once it is done.
    if (sideEl.querySelector('input.rename') || dragSpace.active()) return
    lastSide = key
    const keep = scrollOf(spacesEl, agentsEl, helpersEl)
    const back = rowFocusOf(sideEl)
    const onTerminals = current === 'terminals' && !tests
    const list = v.layout.spaces.map((s) => spaceRow(s, onTerminals && s.id === space?.id, v, crowd.get(s.id), rows))
    hqEl.replaceChildren(hqDesk(doc, spine.placeOf(where()) === spine.HQ, v.reachable, () => void goTo(spine.HQ.view)))
    spacesEl.replaceChildren(...list)
    const focusedPane = focused()
    const g = groups(rows)
    const parts: HTMLElement[] = []
    const section = (title: string, cls: string, items: AgentRow[], foldable = false) => {
      if (items.length === 0) return
      const head = h(doc, 'div', `group ${cls}${foldable ? ' fold' : ''}`, title, {})
      head.append(h(doc, 'span', '', String(items.length)))
      if (foldable) {
        head.setAttribute('role', 'button')
        head.setAttribute('tabindex', '0')
        head.dataset.key = 'fold:idle'
        head.title = idleFolded ? say('term_show_agents') : say('term_hide_agents')
        head.prepend(icon(doc, idleFolded ? 'right' : 'down', 10))
        head.addEventListener('click', () => {
          idleFolded = !idleFolded
          localStorage.setItem('hq.idle-folded', idleFolded ? '1' : '0')
          lastSide = ''
          if (view) drawSide(view)
        })
      }
      parts.push(head)
      if (foldable && idleFolded) return
      // Focusing a pane shows its space and its terminal too.
      for (const r of items) parts.push(agentRow(doc, r, onTerminals && r.pane === focusedPane, () => void act({ type: 'focus', pane: r.pane })))
    }
    section(say('term_needs_you'), 'blocked', g.blocked)
    section(say('term_working'), 'working', g.working)
    section(say('term_idle'), 'idle', g.idle, true)
    section(say('term_unread'), 'idle', g.unread)
    if (parts.length === 0) parts.push(h(doc, 'div', 'none', say('term_no_agents')))
    agentsEl.replaceChildren(...parts)
    drawHelpers(v)
    keep()
    back()
    // A space chosen from the keyboard, or just made, may be below the fold of a long list.
    if (space?.id !== shownSpace) {
      shownSpace = space?.id
      showSpaceRow()
    }
    $('agent-count').textContent = rows.length > 0 ? String(rows.length) : ''
  }

  /** Scrolls the floors so the one on show is in sight. */
  function showSpaceRow(): void {
    const row = spacesEl.querySelector<HTMLElement>('.row.on')
    if (row) spacesEl.scrollTop = scrollToShow(spacesEl.scrollTop, spacesEl.clientHeight, row.offsetTop - spacesEl.offsetTop, row.offsetHeight)
  }
  // The agents and helpers lists growing take height from the floors, which cut the one on show in half.
  const floorsResizer = new ResizeObserver(showSpaceRow)
  floorsResizer.observe(spacesEl)

  let hostState: HostState = { misses: 0, shown: false }
  let hostStarting = false
  function drawHostState(reachable: boolean): void {
    hostState = nextHostState(hostState, reachable, hostSettled)
    const box = $('side-state')
    const act = $<HTMLButtonElement>('side-state-act')
    box.hidden = !hostState.shown
    $('side-state-text').textContent = hostStarting ? HOST_STARTING : HOST_DOWN_WORDS
    act.textContent = HOST_DOWN_ACTION
    act.disabled = hostStarting
  }

  $('side-state-act').addEventListener('click', () => {
    hostStarting = true
    drawHostState(false)
    void backend
      .start()
      .catch((e) => {
        foot.fail('press', errorLine(e))
      })
      .then(() => {
        hostStarting = false
        hostState = { misses: 0, shown: false }
        $('side-state').hidden = true
      })
  })

  let drawnTab: string | undefined
  function drawTabs(v: View): void {
    const space = activeSpace(v.layout)
    const tab = activeTab(space)
    const labels = space?.tabs.map((t) => tabLabel(t, v.panes[t.focus], space.folder)) ?? []
    const rows = agentRows(v)
    const needs = space?.tabs.map((t) => tabNeed(rows, t.id)) ?? []
    const key = JSON.stringify([space?.id, tab?.id, labels, space?.tabs.map((t) => t.id), needs])
    // A name being typed stays while the same terminal is on show: the tabs are drawn again once it is done.
    const naming = tab?.id === drawnTab && tabsEl.querySelector('input.rename') !== null
    if (key !== lastTabs && !dragTab.active() && !naming) {
      lastTabs = key
      drawnTab = tab?.id
      const items: HTMLElement[] = (space?.tabs ?? []).map((t, i) => {
        const el = h(doc, 'div', t.id === tab?.id ? 'tab on' : 'tab', '', { role: 'tab', 'data-tab': t.id })
        const labelEl = h(doc, 'span', 'label', labels[i], { title: `${labels[i]}\n${say('term_double_click_rename')}` })
        labelEl.addEventListener('dblclick', (e) => {
          e.stopPropagation()
          renameIn(doc, labelEl, t.name ?? labels[i], (name) => void act({ type: 'rename_tab', tab: t.id, name }), markFocus)
        })
        const need = needs[i]
        if (need) el.append(needMark(doc, need))
        el.append(labelEl)
        const close = h(doc, 'button', 'close', '×', { title: say('term_close_terminal'), 'aria-label': say('term_close_terminal') })
        const tabAgents = rows.filter((r) => r.tab === t.id)
        const soloAgent = panesOf(t.root).length === 1 ? tabAgents[0] : undefined
        if (soloAgent) {
          close.addEventListener('click', (e) => {
            e.stopPropagation()
            confirmEndPane(soloAgent.pane, soloAgent)
          })
        } else {
          guardedClose(close, tabAgents.length, () => void act({ type: 'close_tab', tab: t.id }))
        }
        el.append(close)
        el.addEventListener('click', () => {
          if (t.id !== tab?.id || current !== 'terminals' || tests) void act({ type: 'show_tab', tab: t.id })
        })
        el.addEventListener('contextmenu', (e) => {
          e.preventDefault()
          if (space) menu.open(e.clientX, e.clientY, tabMenu(space, t, labels[i], labelEl, labels))
        })
        return el
      })
      if (space) {
        const add = h(doc, 'button', '', '+', { id: 'add-tab', title: say('term_new_terminal_key'), 'aria-label': say('term_new_terminal') })
        add.addEventListener('click', () => run('new_tab'))
        items.push(add)
      }
      const was = tabsEl.scrollLeft
      tabsEl.replaceChildren(...items)
      tabsEl.scrollLeft = was
    }
    // The tab on show is always in sight, however many there are.
    const on = tabsEl.querySelector<HTMLElement>('.tab.on')
    if (on) {
      const room = tabsEl.querySelector<HTMLElement>('#add-tab')?.offsetWidth ?? 0
      if (on.offsetLeft < tabsEl.scrollLeft) tabsEl.scrollLeft = on.offsetLeft
      else if (on.offsetLeft + on.offsetWidth > tabsEl.scrollLeft + tabsEl.clientWidth - room) tabsEl.scrollLeft = on.offsetLeft + on.offsetWidth - tabsEl.clientWidth + room
    }
  }

  const usage = new UsageChip(usageEl, new UsageWatch((kind) => backend.agentUsage(kind), plainError))

  function drawStatus(): void {
    $('working').textContent = view ? workingText(agentRows(view)) : ''
    drawWaiting()
    usage.draw(current === 'terminals' && !tests ? (view?.panes[focused() ?? '']?.agent ?? null) : null)
    $('clock').textContent = clock(new Date())
  }

  /** Marks the focused pane and gives its terminal the keyboard. `asked` is false for a timed look, which must not take
   * the keyboard from wherever the person put it. */
  function markFocus(asked = true): void {
    const tab = activeTab(activeSpace(view?.layout ?? { spaces: [] }))
    const solo = tab ? panesOf(tab.root).length === 1 || maximized.of(tab).hiding > 0 : true
    for (const [id, t] of terms) {
      t.el.classList.toggle('focus', id === tab?.focus)
      t.el.classList.toggle('solo', solo)
    }
    // HQ's web app (or the control page) is in front: the terminals are hidden, so nothing here takes the keyboard.
    if (current !== 'terminals') return
    // Text marked with the mouse (HQ's answer, to copy it) would be unmarked by a terminal taking the keyboard.
    if (!asked && doc.getSelection()?.isCollapsed === false) return
    // A helper's view is in front: the keyboard stays with it once it is taken over, else nowhere.
    if (watched) {
      // The view keeps the keyboard even while it is read only, so nothing typed goes to the terminal covered by it,
      // and Cmd F and copy work in it. A field in it (the find bar) is left alone: a poll must not take it away.
      if (mayTakeKeyboard(doc.activeElement, asked)) watched.term.focus()
      return
    }
    // A panel (Overview, Browser tests) or the end-desk modal is over the terminals: the keyboard
    // stays there, not in the terminal hidden beneath it.
    if (tests || endDialog.isOpen) return
    // Not while a field (the new space folder, a name being typed, a question for HQ) or the New desk modal has it.
    if (tab && mayTakeKeyboard(doc.activeElement, asked) && !deskForm) terms.get(tab.focus)?.focus()
  }

  function drawStage(v: View, asked: boolean): void {
    const space = activeSpace(v.layout)
    const tab: Tab | undefined = activeTab(space)
    // A host that does not answer is said in the sidebar; "no terminals yet" would be a guess then.
    empty.hidden = v.layout.spaces.length > 0 || !v.reachable
    if (v.layout.spaces.length === 0 && v.reachable) newFolder.open()
    const want = tab ? maximized.of(tab) : { panes: [], dividers: [], hiding: 0 }
    const wantIds = new Set(want.panes.map((p) => p.id))
    // Panes out of sight behind a full size one still belong to this terminal: they are kept.
    const here = new Set(tab ? panesOf(tab.root) : [])
    const existing = new Set(v.layout.spaces.flatMap((s) => s.tabs.flatMap((t) => panesOf(t.root))))
    const now = Date.now()
    for (const id of here) used.set(id, now)
    for (const [id, t] of terms) {
      if (!existing.has(id)) {
        // Closed for good.
        t.dispose()
        terms.delete(id)
        used.delete(id)
      } else if (!wantIds.has(id)) {
        // In another tab: kept attached and out of sight, so coming back is instant.
        t.hide()
      }
    }
    // Only so many may wait out of sight; the ones used longest ago go first. Their shells run on.
    const waiting = [...terms.keys()].filter((id) => !here.has(id)).sort((a, b) => (used.get(a) ?? 0) - (used.get(b) ?? 0))
    for (const id of waiting.slice(0, Math.max(0, waiting.length - KEEP_HIDDEN))) {
      terms.get(id)?.dispose()
      terms.delete(id)
      used.delete(id)
    }
    const rows = agentRows(v)
    for (const box of want.panes) {
      let t = terms.get(box.id)
      const fresh = !t
      if (!t) {
        t = new PaneTerm(
          box.id,
          backend,
          {
            finished: () => void act({ type: 'close_pane', pane: box.id }, { stay: true }),
            focused: () => focusPane(box.id),
            ask: () => openAsk(box.id),
            maximize: () => toggleMaximized(box.id),
          },
          doc,
        )
        terms.set(box.id, t)
        stage.append(t.el)
      }
      if (tab) {
        const hdr = paneHeaderData(v, tab, box.id, rows)
        t.setHeader(doc, hdr.agent, hdr.label, hdr.edge)
      }
      t.setHiding(doc, want.hiding)
      place(t.el, box)
      t.reveal()
      if (fresh) t.start(hostReady)
    }
    dividers.draw(want.dividers)
    // Fit after the boxes have their sizes.
    for (const t of terms.values()) t.refit()
    markFocus(asked)
  }

  /** A divider was dragged: drawn at once, told to the host once the hand rests. */
  let ratioTimer: ReturnType<typeof setTimeout> | undefined
  function dragRatio(split: string, ratio: number): void {
    const tab = activeTab(activeSpace(view?.layout ?? { spaces: [] }))
    if (!view || !tab) return
    setRatio(tab, split, ratio)
    drawStage(view, true)
    clearTimeout(ratioTimer)
    // Counted as an edit, so a look already on its way does not put the divider back.
    shown += 1
    ratioTimer = setTimeout(() => void backend.act({ type: 'set_ratio', split, ratio }).catch(() => undefined), RATIO_MS)
  }

  function setRatio(tab: Tab, split: string, ratio: number): void {
    const walk = (n: Tab['root']): void => {
      if (n.kind === 'split') {
        if (n.id === split) n.ratio = ratio
        walk(n.a)
        walk(n.b)
      }
    }
    walk(tab.root)
  }

  // ---- the folder box and the sidebar ----------------------------------------------------------
  const sidebar = new SidebarView(doc, {
    setWidth: (px) => backend.setSidebar(px),
    settled: refitAll,
  })
  const newFolder = createOpenFolder(doc, backend, {
    view: () => view,
    show,
    reveal: () => sidebar.revealSpaces(),
    closed: markFocus,
  })
  function refitAll(): void {
    for (const t of terms.values()) t.refit()
  }
  drawRooms()
  stepOutBtn.append(icon(doc, 'stepout', 14), h(doc, 'span', '', say('term_step_out')), h(doc, 'kbd', '', 'Cmd Esc'))
  stepOutBtn.addEventListener('click', () => run('step_out'))
  waitingEl.addEventListener('click', () => void goTo('web:/inbox'))
  clockEl.addEventListener('click', () => void shift.open())

  // ---- keeping up ----------------------------------------------------------------------------
  // The mods folder changes when the owner asks HQ for one, not every second, so it is read on
  // every fourth look (and at once after a press in the mods panel, which answers with its own view).
  let looks = 0
  /** Spend per desk HQ started; stays empty when this HQ cannot be read (a paired hub, or HQ is down). */
  let spend = new Map<string, DeskSpend>()
  async function readSpend(): Promise<void> {
    const next = spendBySession(await backend.hubRead({ kind: 'desk_spend' }).catch(() => null))
    if (JSON.stringify([...next]) === JSON.stringify([...spend])) return
    spend = next
    lastSide = ''
    if (view) drawSide(view)
  }
  async function refresh(): Promise<void> {
    if (busy || stopped) return
    busy = true
    try {
      // A look that started before an edit and ends after it shows the layout as it was: the new tab vanishes for a
      // poll (and its terminal is thrown away with it). Only a look no edit overtook is drawn.
      const from = shown
      const next = await backend.view()
      if (shown === from) show(next, false)
      if (looks % SPEND_EVERY === 0) void readSpend()
      if (looks++ % MODS_EVERY === 0) showMods(await backend.mods())
      foot.ok('look')
    } catch (e) {
      foot.fail('look', errorLine(e))
    } finally {
      busy = false
    }
  }

  // While the sidebar is being dragged the shells keep their size; they follow once it lets go.
  const resizer = new ResizeObserver(() => {
    if (!sidebar.dragging) refitAll()
  })
  resizer.observe(stage)

  /** Whether the app's window is the one in front. */
  let front = true

  // After the computer sleeps, timers stood still and a view may have been dropped. Look at once on
  // coming back, and let every pane that gave up try again.
  let lastBeat = Date.now()
  const wake = () => {
    lastBeat = Date.now()
    drawStatus()
    for (const t of terms.values()) t.wake()
    void refresh()
  }
  const beat = setInterval(() => {
    const now = Date.now()
    if (now - lastBeat > POLL_MS * 6) {
      wake()
      away.back(now)
      if (current === 'terminals') void shift.offer()
    } else if (front && current !== 'terminals') {
      // Another view of this window covers the page, which then hears no keys or clicks.
      away.seen(now)
    }
    lastBeat = now
  }, POLL_MS)
  const onVisible = () => {
    if (!doc.hidden) wake()
  }
  const onUserInput = () => away.seen(Date.now())
  const onAnyKey = () => {
    keysPressed += 1
    away.seen(Date.now())
  }
  doc.addEventListener('visibilitychange', onVisible)
  doc.addEventListener('pointerdown', onUserInput, { passive: true })
  // Captured: a terminal keeps its keys to itself.
  doc.addEventListener('keydown', onAnyKey, { passive: true, capture: true })
  window.addEventListener('focus', wake)
  void backend
    .onFront((now) => {
      front = now
      if (!now) return away.leaving(Date.now())
      away.back(Date.now())
      if (current === 'terminals') void shift.offer()
    })
    .then((u) => unlisteners.push(u))

  // The clock changes on the minute, not up to ten seconds after it.
  let clockTimer: ReturnType<typeof setTimeout>
  const tickClock = () => {
    drawStatus()
    clockTimer = setTimeout(tickClock, untilNextMinute(Date.now()))
  }
  tickClock()
  // A hidden window does not poll; coming back (`wake`, above) looks at once.
  const timers = [beat, setInterval(visibleOnly(doc, () => void refresh()), POLL_MS)]
  void backend.onPane((event) => (watched?.term.id === event.pane ? watched.term : terms.get(event.pane))?.handle(event)).then((u) => unlisteners.push(u))
  void backend.onCommand(run).then((u) => unlisteners.push(u))
  // Files dropped from Finder: on the sidebar a folder becomes a space; on a terminal the paths are
  // typed there, quoted, as Terminal does.
  void backend
    .onDrop((paths, x) => {
      if (current !== 'terminals' || tests || paths.length === 0) return
      if (x < sidebar.px) {
        void (async () => {
          for (const path of paths) {
            try {
              await newFolder.add(path)
            } catch (e) {
              foot.fail('press', errorLine(e))
            }
          }
        })()
      } else {
        // Over a helper's view, the paths go to the helper (a watched one takes no typing).
        const target = watched ? watched.term : terms.get(focused() ?? '')
        target?.paste(`${paths.map(shellQuote).join(' ')} `)
      }
    })
    .then((u) => unlisteners.push(u))
  void backend
    .onView((name) => {
      current = name
      if (name !== 'terminals') {
        expectOwn = false
        releaseKeys()
        setTests(false)
      } else if (expectOwn) {
        expectOwn = false
      } else {
        // Somebody asked for the terminals (a menu key, a link): the panel gives way.
        setTests(false)
      }
      placeChanged()
      if (name !== 'terminals') return
      void shift.offer()
      setTimeout(markFocus, 30)
      // A link may have moved the focus to another pane.
      void refresh()
    })
    .then((u) => unlisteners.push(u))
  // What waits in HQ, as the web app's page title says it, for the number on the Needs you row.
  void backend
    .onWaiting((n) => {
      if (n === webWaiting) return
      webWaiting = n
      if (view) drawSide(view)
      drawRooms()
      drawWaiting()
    })
    .then((u) => unlisteners.push(u))
  // The shell may have restored a view before this page could hear about it.
  void backend
    .current()
    .then((name) => {
      if (name === current) return
      current = name
      if (name !== 'terminals') {
        releaseKeys()
        setTests(false)
      }
      placeChanged()
    })
    .catch(() => undefined)
  // The layout is drawn at once; the shells attach as soon as the host answers.
  void refresh()
  void hostReady.then(refresh)
  // Opening the app after a night is coming back too.
  away.back(Date.now())
  void hostReady.then(() => shift.offer())

  return {
    stop() {
      stopped = true
      clearTimeout(clockTimer)
      for (const t of timers) clearInterval(t)
      doc.removeEventListener('visibilitychange', onVisible)
      doc.removeEventListener('pointerdown', onUserInput)
      doc.removeEventListener('keydown', onAnyKey, true)
      doc.removeEventListener('keydown', onModKey, true)
      doc.removeEventListener('keydown', onEscapeKey, true)
      doc.removeEventListener('mousedown', keepFocus)
      window.removeEventListener('focus', wake)
      for (const u of unlisteners) u()
      resizer.disconnect()
      floorsResizer.disconnect()
      endDialog.dispose()
      foot.dispose()
      closeHelper()
      for (const t of terms.values()) t.dispose()
      terms.clear()
    },
  }
}
