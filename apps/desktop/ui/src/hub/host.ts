// This computer: HQ host status, start/stop/restart, log sheet and program chooser.
import { invoke } from '@tauri-apps/api/core'
import { t, tn } from '../../../../hq-web/src/strings'
import { clock as clockOf, describe, lastRunText, reachWords, sizeText, stopIsRisky, type Reach, type Report } from '../thisComputer'
import { $, confirmDialog, copy, el, guarded, message, onPress, openLayer, setNeeds, shortPath, show, toast, tone } from './dom'
import type { Pairing } from './devices'

interface Settings {
  start_host_on_launch: boolean
  proxy_port: number
  bridge_port: number
  relay: string
  device_name: string
  hq_path: string | null
  look_for_helper_updates: boolean
  try_it_dir: string | null
  usual_start_secs: number | null
  recent_start_secs: number[]
  connection_sheet_day: string | null
  bundle_rename_handled: boolean
  share_model: boolean
  shared_model: string | null
}

interface HostLog {
  path: string
  lines: string[]
  version: string | null
  exit_code: number | null
}

const HUB_WEB_SERVICE = 'web'
/** Reading the power settings runs programs, so it is not done on every poll. */
const REACH_EVERY_MS = 30_000
let reach: Reach | undefined
let reachReadAt = 0
const MIN_FREE_BYTES = 200 * 1024 * 1024

let report: Report | undefined

export function currentReport(): Report | undefined {
  return report
}

/** The paired hub's name, and whether another program holds the port its pages come through. */
export async function pairedHub(): Promise<{ name: string | null; portHeld: boolean }> {
  const { forwards, peers } = await invoke<Pairing>('pairing_snapshot')
  const web = forwards.filter((f) => f.service === HUB_WEB_SERVICE)
  return {
    name: peers.find((p) => p.short_id === web[0]?.peer_short)?.name ?? null,
    portHeld: web.some((f) => f.running_elsewhere),
  }
}

function renderHostActions(r: Report, v: ReturnType<typeof describe>) {
  const answering = r.state === 'running' || r.state === 'external'
  const ours = r.state === 'running' || r.state === 'starting'
  const noProgram = v.kind === 'not_found'
  show('host-start', !ours && r.state !== 'external' && !noProgram && v.kind !== 'locked' && v.kind !== 'port_held')
  $('host-start').textContent = r.serves_hub ? t('hub_phone_start') : t('hub_start')
  show('open-hq', !noProgram && v.kind !== 'locked')
  $<HTMLButtonElement>('open-hq').disabled = !answering || v.openWhy !== null
  $('hub-open-why').textContent = noProgram || v.kind === 'locked' ? '' : (v.openWhy ?? '')
  show('host-stop', ours && !noProgram)
  $('host-stop').textContent = r.serves_hub ? t('hub_phone_stop') : t('hub_stop_act')
  show('host-restart', v.kind === 'slow')
  show('choose-program', noProgram)
  show('look-again', noProgram || v.kind === 'port_held')
  show('allow-helpers', v.kind === 'locked')
  show('copy-details', v.kind === 'stopped')
  show('paste-row', noProgram)
  if (noProgram) $('hub-lines').append(el('p', t('hub_looked_in'), 'hub-why'))
}

function renderHostSettings(r: Report, settings: Settings) {
  $('launch-title').textContent = t('hub_launch_row')
  $('launch-note').textContent = t('hub_launch_note')
  $('set-start-on-launch').setAttribute('aria-checked', String(settings.start_host_on_launch))
  $('program-title').textContent = t('hub_program_title')
  const program = r.program
  $('program-value').textContent = program
    ? program.version
      ? t('hub_program_value', { path: shortPath(program.path), version: program.version.replace(/^hq /, '') })
      : t('hub_program_value_unknown', { path: shortPath(program.path) })
    : t('hub_not_found_state')
  $('change-program').textContent = t('hub_change')
  $('log-title').textContent = r.state === 'running' ? t('hub_log_started') : t('hub_log_title')
  $('log-value').textContent = r.state === 'external'
    ? t('hub_log_elsewhere')
    : r.last_run
      ? lastRunText(r.last_run, new Date())
      : t('hub_log_none')
  $('open-log').textContent = t('hub_log_open')
  $('paste-label').textContent = t('hub_paste_path')
}

async function renderReach() {
  if (!reach || Date.now() - reachReadAt >= REACH_EVERY_MS) {
    reachReadAt = Date.now()
    reach = await invoke<Reach>('reachable_status')
  }
  show('reach-row', reach.supported)
  show('wake-row', reach.supported)
  if (!reach.supported) return
  const words = reachWords(reach)
  $('reach-title').textContent = t('hub_reach_row')
  $('reach-note').textContent = words.note
  $('set-keep-reachable').setAttribute('aria-checked', String(reach.on))
  const floor = $<HTMLSelectElement>('reach-floor')
  floor.setAttribute('aria-label', t('hub_reach_floor'))
  floor.hidden = !reach.on
  // A poll must not move the choice under an open list.
  if (document.activeElement !== floor) floor.value = String(reach.floor_percent)
  $('wake-title').textContent = t('hub_wake_row')
  $('wake-value').textContent = words.wake
  $('set-up-wake').textContent = t('hub_wake_set_up')
  show('set-up-wake', words.ask)
}

export async function refreshHost() {
  const [r, hub, settings] = await Promise.all([
    invoke<Report>('host_status'),
    pairedHub(),
    invoke<Settings>('settings_get'),
  ])
  report = r
  const v = describe(r, hub.portHeld, hub.name)
  $('hub-title').textContent = v.title
  const state = $('hub-state')
  state.textContent = v.state
  tone(state, v.tone)
  // The header's status line says the same, as the phone's top bar does.
  $('hub-status').textContent = v.state
  $('hub-dot').className = `a-dot${v.tone === 'needs' ? ' warn' : v.tone === 'working' ? ' work' : ''}`
  $('hub-card').className = `a-card${v.tone === 'needs' ? ' needs' : ''}`
  $('hub-lines').replaceChildren(...v.lines.map((l) => el('p', l)))
  renderHostActions(r, v)
  const going = v.kind === 'on' || v.kind === 'phone_on'
  const needs = r.helpers.needs_you.length
  show('helpers-row', going && r.helpers.working.length + needs > 0)
  $('helpers-row-title').textContent = tn('hub_helpers_row', r.helpers.working.length)
  show('helpers-row-state', needs > 0)
  $('helpers-row-state').textContent = needs > 0 ? t('hub_helpers_row_needs', { count: needs }) : ''
  show('first-signin', r.hub_web)
  $('first-signin-title').textContent = t('hub_first_signin_title')
  $('first-signin-note').textContent = t('hub_first_signin_note')
  renderHostSettings(r, settings)
  await renderReach()
  setNeeds('terminals', needs)
  if (r.almost_full && r.state === 'stopped' && r.free_bytes !== null) {
    const needed = sizeText(MIN_FREE_BYTES - r.free_bytes)
    $('hub-lines').append(el('p', `${t('reason_almost_full')} ${t('hub_almost_full_fix', { size: needed })}`))
  }
}

async function showLog() {
  const log = await invoke<HostLog>('host_log')
  $('sheet-title').textContent = t('hub_log_sheet_title')
  $('sheet-note').textContent = `${t('hub_log_hidden_note')} ${t('hub_log_path', { path: shortPath(log.path) })}`
  $('sheet-log').textContent = log.lines.length ? log.lines.join('\n') : t('hub_log_none')
  $('sheet-close').textContent = t('close')
  const done = $<HTMLButtonElement>('sheet-close')
  done.onclick = openLayer('sheet', done)
  // The newest lines are the ones asked about.
  $('sheet-log').scrollTop = $('sheet-log').scrollHeight
}

async function copyDetails() {
  if (!report) return
  const log = await invoke<HostLog>('host_log')
  const at = report.exited_at ? clockOf(report.exited_at) : ''
  const head = [
    log.exit_code === null ? t('hub_exit_no_code', { time: at }) : t('hub_exit_code', { code: log.exit_code, time: at }),
    t('hub_log_path', { path: shortPath(log.path) }),
    log.version ?? '',
  ].filter(Boolean)
  await copy([...head, '', ...log.lines].join('\n'))
}

async function pickProgram(path?: string) {
  $('program-error').textContent = ''
  try {
    await invoke('pick_program', { path: path ?? null })
  } catch (e) {
    const code = message(e)
    if (code === 'cancelled') return
    $('program-error').textContent =
      code === 'refused' ? t('hub_refused_program') : code === 'not_hq' ? t('hub_not_hq_program') : t('hub_missing_program')
  }
  await refreshHost()
}

async function stopHost() {
  if (!report) return
  const risky = stopIsRisky(report)
  const names = report.helpers.working.join(', ')
  const phone = report.serves_hub
  const yes = await confirmDialog({
    title: phone ? t('hub_stop_here_title') : t('hub_stop_title'),
    body: phone ? t('hub_stop_here_body') : risky ? t('hub_stop_working', { names }) : t('hub_stop_idle'),
    keep: phone ? t('hub_stop_here_keep') : t('stop_helper_keep'),
    act: phone ? t('hub_phone_stop') : t('hub_stop_act'),
    danger: risky,
  })
  if (!yes) return
  await invoke('host_stop')
  await refreshHost()
}

async function unlockHelpers() {
  const yes = await confirmDialog({
    title: t('hub_allow_title'),
    body: t('hub_allow_body'),
    keep: t('hub_allow_keep'),
    act: t('hub_allow_confirm'),
    danger: false,
  })
  if (!yes) return
  await invoke('host_unlock')
  toast(t('hub_allowed_done'))
  await refreshHost()
}

export function wireHost(onOpenStaff: () => void) {
  onPress('host-start', 'host-error', async () => {
    await invoke('host_start', { restart: false })
    await refreshHost()
  })
  onPress('host-stop', 'host-error', stopHost)
  onPress('host-restart', 'host-error', async () => {
    await invoke('host_stop')
    await invoke('host_start', { restart: true })
    await refreshHost()
  })
  $('choose-program').textContent = t('hub_choose_program')
  $('look-again').textContent = t('hub_look_again')
  $('allow-helpers').textContent = t('hub_allow_act')
  onPress('look-again', 'host-error', async () => {
    // Forwards are opened when pairing starts, so a restart tries the port again.
    await invoke('pairing_stop')
    await invoke('pairing_start')
    await refreshHost()
  })
  onPress('choose-program', 'program-error', () => pickProgram())
  onPress('change-program', 'program-error', () => pickProgram())
  onPress('paste-use', 'program-error', () => pickProgram($<HTMLInputElement>('paste-path').value.trim()))
  onPress('open-log', 'host-error', showLog)
  onPress('copy-details', 'host-error', copyDetails)
  onPress('allow-helpers', 'host-error', unlockHelpers)
  onPress('open-hq', 'host-error', () => invoke('open_main_window', { path: '/' }))
  onPress('set-start-on-launch', 'host-error', async () => {
    const settings = await invoke<Settings>('settings_get')
    settings.start_host_on_launch = !settings.start_host_on_launch
    await invoke('settings_save', { settings })
    await refreshHost()
  })
  onPress('set-keep-reachable', 'host-error', async () => {
    await invoke('reachable_set', { on: !reach?.on })
    reach = undefined
    await refreshHost()
  })
  onPress('set-up-wake', 'host-error', async () => {
    try {
      await invoke('reachable_setup')
    } catch (e) {
      // Closing macOS's password dialog is a choice, not a fault.
      if (message(e) !== 'cancelled') throw e
    }
    reach = undefined
    await refreshHost()
  })
  $('reach-floor').addEventListener('change', () => {
    void guarded('host-error', async () => {
      await invoke('reachable_set', { floor: Number($<HTMLSelectElement>('reach-floor').value) })
      reach = undefined
      await refreshHost()
    })
  })
  $('helpers-row').addEventListener('click', onOpenStaff)
}
