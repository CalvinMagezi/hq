// This computer: HQ host status, start/stop/restart, log sheet and program chooser.
import { invoke } from '@tauri-apps/api/core'
import { t, tn } from '../../../../hq-web/src/strings'
import { clock as clockOf, describe, sizeText, stopIsRisky, type Report } from '../thisComputer'
import { $, confirmDialog, copy, el, guarded, message, shortPath, show, toast, tone } from './dom'
import type { Forward, Pairing } from './devices'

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
const MIN_FREE_BYTES = 200 * 1024 * 1024

let report: Report | undefined

export function currentReport(): Report | undefined {
  return report
}

export async function heldHubForward(): Promise<Forward | undefined> {
  const pairing = await invoke<Pairing>('pairing_snapshot')
  return pairing.forwards.find((f) => f.service === HUB_WEB_SERVICE && f.running_elsewhere)
}

export async function hubName(): Promise<string | null> {
  const pairing = await invoke<Pairing>('pairing_snapshot')
  const forward = pairing.forwards.find((f) => f.service === HUB_WEB_SERVICE)
  return pairing.peers.find((p) => p.short_id === forward?.peer_short)?.name ?? null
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
  $('launch-title').textContent = t('hub_launch_title')
  $('launch-note').textContent = `${t('hub_launch_row')}. ${t('hub_launch_note')}`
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
      ? t('hub_log_last_run', { from: clockOf(r.last_run.started_at), to: clockOf(r.last_run.ended_at) })
      : t('hub_log_none')
  $('open-log').textContent = t('hub_log_open')
  $('paste-label').textContent = t('hub_paste_path')
}

export async function refreshHost() {
  const [r, held, hub, settings] = await Promise.all([
    invoke<Report>('host_status'),
    heldHubForward(),
    hubName(),
    invoke<Settings>('settings_get'),
  ])
  report = r
  const v = describe(r, held !== undefined, hub)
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
  $('tab-need').textContent = String(needs)
  show('tab-need', needs > 0)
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
  show('scrim', true)
  show('sheet', true)
}

function closeSheet() {
  show('scrim', false)
  show('sheet', false)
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

export function wireHost() {
  $('sheet-close').addEventListener('click', closeSheet)
  $('scrim').addEventListener('click', closeSheet)
  $('host-start').addEventListener('click', () =>
    guarded('host-error', async () => {
      await invoke('host_start', { restart: false })
      await refreshHost()
    }),
  )
  $('host-stop').addEventListener('click', () => guarded('host-error', stopHost))
  $('host-restart').addEventListener('click', () =>
    guarded('host-error', async () => {
      await invoke('host_stop')
      await invoke('host_start', { restart: true })
      await refreshHost()
    }),
  )
  $('choose-program').textContent = t('hub_choose_program')
  $('look-again').textContent = t('hub_look_again')
  $('allow-helpers').textContent = t('hub_allow_act')
  $('look-again').addEventListener('click', () =>
    guarded('host-error', async () => {
      // Forwards are opened when pairing starts, so a restart tries the port again.
      await invoke('pairing_stop')
      await invoke('pairing_start')
      await refreshHost()
    }),
  )
  $('choose-program').addEventListener('click', () => void pickProgram())
  $('change-program').addEventListener('click', () => void pickProgram())
  $('paste-use').addEventListener('click', () => void pickProgram($<HTMLInputElement>('paste-path').value.trim()))
  $('open-log').addEventListener('click', () => guarded('host-error', showLog))
  $('copy-details').addEventListener('click', () => guarded('host-error', copyDetails))
  $('allow-helpers').addEventListener('click', () => guarded('host-error', unlockHelpers))
  $('open-hq').addEventListener('click', () => guarded('host-error', () => invoke('open_main_window', { path: '/' })))
  $('set-start-on-launch').addEventListener('click', () =>
    guarded('host-error', async () => {
      const settings = await invoke<Settings>('settings_get')
      settings.start_host_on_launch = !settings.start_host_on_launch
      await invoke('settings_save', { settings })
      await refreshHost()
    }),
  )
}
