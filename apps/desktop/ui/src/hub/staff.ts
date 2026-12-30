// Staff: running agent work, installed helpers and per-helper detail controls.
import { invoke } from '@tauri-apps/api/core'
import { t, type StringKey } from '../../../../hq-web/src/strings'
import { agoText, clock as clockOf } from '../thisComputer'
import { ACTION_KEY, afterTry, grouped, minutesLeft, nothingFound, rowAction, rowLine, shortHome, stateLabel, tone as stateTone, type HelperView } from '../helpers'
import { $, button, card, confirmDialog, copy, el, groupHead, guarded, message, onPress, redraw, setNeeds, shortPath, show, toast } from './dom'
import { currentReport, pairedHub } from './host'
import { agentLook } from '../terminals/agents'

interface ClaudeHub {
  name: string
  lines: [string, string]
  added: boolean
  failed: boolean
}
interface HelpersReport {
  helpers: HelperView[]
  hubs: ClaudeHub[]
  host_up: boolean
  locked: boolean
  looks_for_updates: boolean
  try_it_dir: string
}
interface TryOutcome {
  state: HelperView['state']
  shown: string
  link_ready: boolean
}
type Need = 'blocked' | 'done' | 'working' | 'idle' | 'unknown' | 'exited'
interface Agent {
  name: string
  agent: string | null
  need: Need
  title: string
  cwd: string
  quiet_secs: number
  age_secs: number
}
interface Agents {
  reachable: boolean
  agents: Agent[]
}

const CHECK_POLL_MS = 600
const MS_PER_SECOND = 1000
const ATTENTION_STATES: ReadonlyArray<HelperView['state']> = ['needs_signin', 'needs_you', 'not_connected', 'check_failed']
const TRYABLE_STATES: ReadonlyArray<HelperView['state']> = ['ready', 'not_connected', 'update_available', 'needs_signin', 'needs_you']
const NEED_LABEL: Record<Need, string> = {
  blocked: t('helper_state_needs'),
  done: t('helper_state_finished'),
  working: t('helper_state_working'),
  idle: t('helper_state_ready'),
  unknown: t('helper_state_working'),
  exited: t('helper_state_stopped'),
}

let detailId: string | null = null
let checking = false
let askedFor: string | null = null
let signinSince: number | null = null
let lastTry: { id: string; at: number; outcome: TryOutcome } | undefined
let checkedAt: number | null = null

const everChecked = () => localStorage.getItem('hh-checked') === '1'

function stateChip(s: HelperView['state']): HTMLElement {
  const tone = stateTone(s)
  return el('span', stateLabel(s), `a-state${tone === 'amber' ? ' needs' : tone === 'blue' ? ' working' : ''}`)
}

function agentRow(a: Agent): HTMLElement {
  const row = el('div', '', 'a-li')
  const main = el('div', '', 'a-li-main')
  main.append(
    el('b', a.name),
    el('span', a.title || shortPath(a.cwd)),
    el('span', t('hh_started', { name: a.agent ? agentLook(a.agent).name : a.name, ago: agoText(a.age_secs) }), 'muted'),
  )
  row.append(main, el('span', NEED_LABEL[a.need], a.need === 'blocked' ? 'a-state needs' : 'a-state'))
  // The helper's own page is in the HQ window; a pane here has no session id, so it opens Helpers.
  row.classList.add('hub-hit')
  row.tabIndex = 0
  row.setAttribute('role', 'link')
  const go = () => void guarded('helpers-error', () => invoke('open_main_window', { path: '/helpers' }))
  row.addEventListener('click', go)
  row.addEventListener('keydown', (e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), go()))
  return row
}

async function refreshAgents() {
  const view = await invoke<Agents>('host_agents')
  const servesHub = view.reachable && currentReport()?.serves_hub === true
  const who = servesHub ? ((await pairedHub()).name ?? t('hub_lockdown_who_phone')) : null
  setNeeds('terminals', view.agents.filter((a) => a.need === 'blocked').length)
  const rows = view.agents.map((a) => [a.name, a.agent, a.title, a.cwd, a.need, agoText(a.age_secs)])
  redraw('hh-work', [view.reachable, who, rows], () => {
    if (!view.reachable) return [el('p', t('hh_hq_off'), 'hub-why')]
    const parts: HTMLElement[] = []
    if (who !== null) {
      const phone = card(t('hh_phone_title'))
      phone.append(el('p', t('hh_phone_body', { who }), 'hub-why'))
      parts.push(phone)
    }
    if (view.agents.length === 0) return [...parts, el('p', t('hh_none_work'), 'hub-why')]
    const set = el('div', '', 'a-set hub-set')
    set.append(...view.agents.map(agentRow))
    const group = el('div')
    group.append(groupHead(t('hh_group_work')), set)
    return [...parts, group]
  })
}

function helperRow(h: HelperView): HTMLElement {
  const row = el('div', '', 'a-li')
  const main = el('div', '', 'a-li-main')
  main.append(el('b', h.name), el('span', rowLine(h, h.new_here)))
  const open = el('button', '', 'hub-row-open')
  open.type = 'button'
  open.append(main)
  open.addEventListener('click', () => void openDetail(h.id))
  row.append(open, stateChip(h.state))
  const act = rowAction(h)
  if (act) {
    const b = button(t(ACTION_KEY[act]), () => void openDetail(h.id))
    b.className = 'a-btn compact secondary'
    row.append(b)
  }
  return row
}

function renderHelpersList(r: HelpersReport) {
  const needsFirst = !everChecked() && !checking
  show('hh-first', needsFirst)
  show('hh-lock', r.locked)
  show('hh-none', everChecked() && nothingFound(r.helpers) && !checking)
  show('hh-check-all', everChecked())
  $('hh-checked').textContent = checkedAt ? t('hh_checked', { time: clockOf(Math.floor(checkedAt / MS_PER_SECOND)) }) : t('hh_not_checked')
  const pending = r.helpers.filter((h) => h.state === 'checking').length
  const total = r.helpers.filter((h) => h.group !== 'app').length
  $('hh-checking').textContent = pending > 0 ? `${t('hh_checking_head', { n: total, done: total - pending })} ${t('hh_checking_note')}` : ''
  redraw('hh-groups', [needsFirst, r.helpers], () => (needsFirst ? [] : helperGroupsOf(r)))
}

function helperGroupsOf(r: HelpersReport): HTMLElement[] {
  const g = grouped(r.helpers)
  const group = (title: string, note: string, rows: HelperView[]): HTMLElement[] => {
    if (!rows.length) return []
    const box = el('div')
    const list = el('div', '', 'a-set hub-set')
    list.append(...rows.map(helperRow))
    box.append(groupHead(title, note), list)
    return [box]
  }
  return [
    ...group(t('hh_group_coding'), '', g.coding),
    ...group(t('hh_group_general'), t('hh_group_general_note'), g.general),
    ...group(t('hh_group_apps'), t('hh_group_apps_note'), g.app),
  ]
}

function labelHelpers() {
  const text: Record<string, StringKey> = {
    'hh-intro': 'hh_intro',
    'hh-check-all': 'hh_check_all',
    'hh-first-title': 'hh_first_title',
    'hh-first-body': 'hh_first_body',
    'hh-first-body2': 'hh_first_body2',
    'hh-first-act': 'hh_first_act',
    'hh-lock-title': 'hh_lock_title',
    'hh-lock-state': 'hh_lock_state',
    'hh-lock-body': 'hh_lock_body',
    'hh-lock-go': 'hh_lock_go',
    'hh-none-title': 'hh_none_title',
    'hh-none-body': 'hh_none_body',
    'hh-none-copy': 'hh_copy',
    'hh-none-note': 'hh_none_note',
  }
  for (const [id, key] of Object.entries(text)) $(id).textContent = t(key)
  $('hh-none-line').textContent = 'npm install -g @anthropic-ai/claude-code'
}

async function runCheck(id: string | null, again: boolean) {
  checking = true
  localStorage.setItem('hh-checked', '1')
  // Each look waits for the one before it, so a slow answer never has the next pile up behind it.
  let asking = false
  const poll = window.setInterval(() => {
    if (asking) return
    asking = true
    void refreshHelpers()
      .catch(() => undefined)
      .finally(() => (asking = false))
  }, CHECK_POLL_MS)
  try {
    await invoke<HelpersReport>('helpers_check', { id, again })
    checkedAt = Date.now()
  } finally {
    window.clearInterval(poll)
    checking = false
  }
  await refreshHelpers()
}

export async function refreshHelpers() {
  const r = await invoke<HelpersReport>('helpers_list')
  const needs = r.helpers.filter((h) => rowAction(h) !== null && ATTENTION_STATES.includes(h.state)).length
  setNeeds('programs', needs)
  if (detailId) renderDetail(r)
  else {
    renderHelpersList(r)
    await refreshAgents()
  }
}

async function openDetail(id: string) {
  detailId = id
  show('helpers-list', false)
  show('helper-detail', true)
  $('helpers-error').textContent = ''
  await refreshHelpers()
  $('helper-detail').querySelector('button')?.focus()
  if (everChecked()) void guarded('helpers-error', () => runCheck(id, false))
}

function closeDetail() {
  detailId = null
  askedFor = null
  show('helper-detail', false)
  show('helpers-list', true)
  $('helpers-error').textContent = ''
  void guarded('helpers-error', refreshHelpers)
}

function copyLine(line: string): HTMLElement {
  const row = el('p', '', 'row')
  const copyBtn = button(t('hh_copy'), () => void copy(line, t('hh_copied')))
  copyBtn.className = 'a-btn compact secondary'
  row.append(el('code', line), copyBtn)
  return row
}

async function restoreHelper(id: string) {
  try {
    await invoke('helper_restore', { id })
  } catch (e) {
    $('helpers-error').textContent = message(e) || t('hd_undo_failed')
  }
  await refreshHelpers()
}

async function toggleHelperConnection(h: HelperView) {
  try {
    if (h.connected) {
      await invoke('helper_disconnect', { id: h.id, hub: null })
      toast(t('hd_conn_toast', { name: h.name }), t('hd_undo'), () => void guarded('helpers-error', () => restoreHelper(h.id)))
    } else {
      await invoke('helper_connect', { id: h.id, hub: null })
      toast(t('hd_conn_added', { name: h.name }))
    }
  } catch (e) {
    $('helpers-error').textContent = t('hd_conn_failed', { error: message(e) })
  }
  await refreshHelpers()
}

function pairedHubRow(h: HelperView, hub: ClaudeHub): HTMLElement {
  const line = el('p', '', 'row')
  const label = el('span')
  label.append(el('b', t('hd_conn_paired', { hub: hub.name })), el('br'), el('span', t('hd_conn_paired_note'), 'muted'), el('br'), el('span', hub.lines.join(' · '), 'muted'))
  const b = button(hub.added ? t('hd_conn_remove') : t('hh_act_connect'), () =>
    void guarded('helpers-error', async () => {
      await invoke(hub.added ? 'helper_disconnect' : 'helper_connect', { id: h.id, hub: hub.name })
      await refreshHelpers()
    }),
  )
  b.className = 'a-btn compact secondary'
  line.append(label, b)
  return line
}

function connectCard(h: HelperView, r: HelpersReport): HTMLElement {
  const c = card(t('hd_connected_title'), el('span', h.connected ? t('hd_conn_state_on') : t('hd_conn_state_off'), h.connected ? 'a-state' : 'a-state needs'))
  if (h.group === 'general') {
    c.append(el('p', t('hd_conn_none_general'), 'hub-why'))
    return c
  }
  if (!h.can_connect) {
    c.append(el('p', t('hd_conn_none_yet', { name: h.name }), 'hub-why'))
    return c
  }
  c.append(el('b', t('hd_conn_this')), el('p', t('hd_conn_this_note', { name: h.name }), 'hub-why'))
  const act = el('div', '', 'a-card-actions')
  const toggle = button(h.connected ? t('hd_conn_remove') : t('hh_act_connect'), () => void guarded('helpers-error', () => toggleHelperConnection(h)))
  toggle.className = h.connected ? 'a-btn secondary' : 'a-btn'
  act.append(toggle)
  c.append(act)
  if (h.id === 'claude-code' || h.id === 'claude-desktop') {
    c.append(...r.hubs.map((hub) => pairedHubRow(h, hub)))
  }
  return c
}

async function tryIt(h: HelperView, confirmed: boolean, signin: boolean) {
  const outcome = await invoke<TryOutcome>('helper_try', { id: h.id, confirmed, signin })
  lastTry = { id: h.id, at: Date.now(), outcome }
  if (outcome.state === 'needs_you') askedFor = h.id
  if (signin && outcome.link_ready) signinSince = Date.now()
  await refreshHelpers()
}

function trySummary(h: HelperView, r: HelpersReport, last: typeof lastTry, time: string): string {
  const rep = currentReport()
  if (rep && rep.state !== 'running' && rep.state !== 'external') return t('hh_try_needs_host')
  if (r.locked) return rep?.serves_hub ? t('hh_phone_try') : t('hd_try_locked')
  if (h.state === 'trying') return t('hd_try_trying', { name: h.name })
  if (!last) return t('hd_try_nothing', { name: h.name })
  const s = afterTry(last.outcome)
  if (s === 'needs_signin') return t('hd_try_signin', { time })
  if (s === 'needs_you') return t('hd_try_stopped')
  if (s === 'check_failed' || s === 'program_not_found') return t('hd_try_failed', { name: h.name })
  return t('hd_try_worked', { time, name: h.name })
}

async function startTry(h: HelperView) {
  askedFor = null
  let confirmed = false
  if (h.group === 'general') {
    confirmed = await confirmDialog({
      title: t('hd_try_general_title', { name: h.name }),
      body: t('hd_try_general_body', { name: h.name }),
      keep: t('hd_try_general_no'),
      act: t('hd_try_general_yes'),
      danger: false,
    })
    if (!confirmed) return
  }
  await tryIt(h, confirmed, false)
}

function tryCard(h: HelperView, r: HelpersReport): HTMLElement {
  const c = card(t('hd_try_title'))
  const last = lastTry && lastTry.id === h.id ? lastTry : undefined
  const time = last ? clockOf(Math.floor(last.at / MS_PER_SECOND)) : ''
  c.append(el('p', trySummary(h, r, last, time), 'hub-why'))
  if (last) c.append(el('p', `${t('hd_try_last')}: ${time}`, 'hub-why'))
  if (h.group === 'general') c.append(el('p', t('hd_try_general_note', { name: h.name }), 'hub-why'))
  if (h.id === 'antigravity') c.append(el('p', t('hd_try_antigravity'), 'hub-why'))
  c.append(el('p', t('hd_try_no_prompt', { name: h.name }), 'hub-why'))
  if (askedFor === h.id && last) {
    c.append(el('p', t('hd_try_asked', { time, name: h.name }), 'hub-why'), el('p', t('hd_try_asked_real', { name: h.name }), 'hub-why'), el('p', t('hd_try_asked_here', { name: h.name }), 'hub-why'))
    c.append(copyLine(t('hd_try_asked_cmd', { dir: r.try_it_dir, program: h.path ? h.path.split('/').pop()! : h.id })))
  }
  const act = el('div', '', 'a-card-actions')
  if (h.state === 'trying') {
    const stop = button(t('hd_try_stop'), () =>
      void guarded('helpers-error', async () => {
        await invoke('helper_try_stop')
        signinSince = null
        await refreshHelpers()
      }),
    )
    stop.className = 'a-btn secondary'
    act.append(stop)
  } else {
    const go = button(last ? t('hd_try_again') : t('hd_try_title'), () => void guarded('helpers-error', () => startTry(h)))
    go.className = 'a-btn'
    go.disabled = r.locked || !TRYABLE_STATES.includes(h.state)
    act.append(go)
  }
  c.append(act)
  return c
}

function signinCard(h: HelperView): HTMLElement | null {
  if (!h.can_sign_in || h.group === 'app') return null
  const trying = h.state === 'trying'
  if (!trying && h.state !== 'needs_signin') return null
  const c = card(t('hd_signin_title'))
  const left = signinSince ? minutesLeft(signinSince, Date.now()) : '10:00'
  c.append(el('p', t('hd_signin_waiting', { left }), 'hub-why'), el('p', t('hd_signin_body', { name: h.name }), 'hub-why'))
  const act = el('div', '', 'a-card-actions')
  const ask = (open: boolean) =>
    void guarded('helpers-error', async () => {
      try {
        await invoke('helper_signin', { id: h.id, open })
        if (!open) toast(t('hd_signin_copied'))
      } catch {
        $('helpers-error').textContent = t('hd_signin_nolink')
      }
    })
  const copyLink = button(t('hd_signin_copy'), () => ask(false))
  const openPage = button(t('hd_signin_open'), () => ask(true))
  copyLink.className = 'a-btn compact'
  openPage.className = 'a-btn compact secondary'
  const stop = button(t('hd_signin_stop'), () =>
    void guarded('helpers-error', async () => {
      await invoke('helper_try_stop')
      signinSince = null
      await refreshHelpers()
    }),
  )
  stop.className = 'a-btn compact quiet'
  act.append(copyLink, openPage, stop)
  c.append(act, el('p', t('hd_signin_note', { name: h.name }), 'hub-why'))
  if (h.state === 'needs_signin' && !trying) {
    const again = button(t('hh_act_signin'), () => void guarded('helpers-error', () => tryIt(h, h.group === 'general', true)))
    again.className = 'a-btn compact'
    act.prepend(again)
  }
  return c
}

function installCard(h: HelperView): HTMLElement {
  const c = card(t('hd_install_title'))
  if (h.install) {
    c.append(el('p', t('hd_install_body'), 'hub-why'), copyLine(h.install), el('p', t('hd_install_signin'), 'hub-why'), el('p', t('hd_install_node'), 'hub-why'))
  } else c.append(el('p', t('hd_install_none'), 'hub-why'))
  return c
}

function renderDetail(r: HelpersReport) {
  const h = r.helpers.find((x) => x.id === detailId)
  if (!h) return closeDetail()
  const last = lastTry?.id === h.id ? lastTry : undefined
  const signature = [h, r.hubs, r.locked, last, askedFor, currentReport()?.state, signinSince && minutesLeft(signinSince, Date.now())]
  redraw('helper-detail', signature, () => detailOf(h, r))
}

function detailOf(h: HelperView, r: HelpersReport): HTMLElement[] {
  const box = el('div', '', 'hub-stack')
  const back = button(`‹ ${t('hd_back')}`, closeDetail)
  back.className = 'a-btn compact quiet'
  const kind = t(h.group === 'coding' ? 'hd_kind_coding' : h.group === 'general' ? 'hd_kind_general' : 'hd_kind_app')
  const head = el('div', '', 'row')
  const title = el('div')
  title.append(el('h2', h.name), el('p', h.version ? t('hd_kind_version', { kind, version: h.version }) : t('hd_kind_plain', { kind }), 'hub-why'))
  head.append(title, stateChip(h.state))
  box.append(back, head)
  const facts = card(h.name)
  facts.firstChild!.remove()
  const version = h.version ? t(h.version_from_package ? 'hd_ver_package' : 'hd_ver_run', { version: h.version }) : t('hd_ver_none')
  const home = r.try_it_dir.replace(/\/\.hq\/.*$/, '')
  facts.append(el('p', `${t('hd_fact_version')}: ${version}`), el('p', `${t('hd_fact_program')}: ${h.path ? shortHome(h.path, home) : t('hd_ver_none')}`, 'muted'))
  box.append(facts)
  if (h.state === 'not_installed' && h.group !== 'app') {
    box.append(installCard(h))
  } else if (h.state === 'program_not_found') {
    const c = card(t('hd_choose'))
    c.append(el('p', t('hd_notfound_body', { name: h.name }), 'hub-why'), el('p', t('hd_refused'), 'hub-why'))
    box.append(c)
  } else {
    box.append(connectCard(h, r))
    if (h.group === 'app') box.append(el('p', t('hd_app_note'), 'hub-why'))
    else {
      const si = signinCard(h)
      if (si) box.append(si)
      box.append(tryCard(h, r))
    }
  }
  const again = button(t('hd_check_again'), () => void guarded('helpers-error', () => runCheck(h.id, true)))
  again.className = 'a-btn compact secondary'
  box.append(again)
  const tech = el('details')
  tech.append(el('summary', t('hd_tech')), el('p', t('hd_tech_looked'), 'hub-why'))
  if (h.path) tech.append(el('p', t('hd_tech_program', { program: h.name, path: shortHome(h.path, home) }), 'hub-why'))
  for (const key of ['hd_try_rule', 'hd_check_rule', 'hd_connect_rule', 'hd_signin_rule'] as const) tech.append(el('p', t(key), 'hub-why'))
  box.append(tech)
  return [box]
}

export function wireStaff(onOpenComputer: () => void) {
  onPress('hh-first-act', 'helpers-error', () => runCheck(null, false))
  onPress('hh-check-all', 'helpers-error', () => runCheck(null, true))
  $('hh-lock-go').addEventListener('click', onOpenComputer)
  onPress('hh-none-copy', 'helpers-error', () => copy($('hh-none-line').textContent ?? ''))
  labelHelpers()
  // Answers are kept only while the app runs. Once the person has asked for a check, ask again at
  // the start: otherwise every row reads "Not checked yet" and the tab's count is short until then.
  if (everChecked()) void guarded('helpers-error', () => runCheck(null, false))
}
