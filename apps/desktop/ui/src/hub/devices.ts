// Devices: pairing bridge, QR ticket, pending requests, paired peers, model sharing and agent awareness.
import { invoke } from '@tauri-apps/api/core'
import { t, type StringKey } from '../../../../hq-web/src/strings'
import { forwardNote, forwardTitle, offeredWords } from '../services'
import { agoWords, hostStateWords, type HostRow } from './hostState'
import { $, button, clock, confirmDialog, copy, el, guarded, message, onPress, redraw, show, toast, unchanged } from './dom'

interface Qr {
  size: number
  rows: string[]
}
interface Ticket {
  link: string
  qr: Qr | null
  expires_at: number
}
interface Pending {
  id: number
  name: string
  joiner_id: string
  joiner_short: string
  expires_at: number
  tries_left: number
}
interface Peer {
  id: string
  short_id: string
  name: string
  paired_at: number
  last_seen_at: number | null
  /** Whether the newest connection agreed quantum-safe keys; null before there was one. */
  quantum_safe: boolean | null
}
export interface Forward {
  service: string
  peer_short: string
  listen: string
  running_elsewhere: boolean
}
export interface Pairing {
  running: boolean
  host: { id: string; short_id: string; name: string; addrs: string[] } | null
  services: string[]
  forwards: Forward[]
  ticket: Ticket | null
  pending: Pending[]
  peers: Peer[]
  peers_error: string | null
}
type Submitted =
  | { result: 'accepted' | 'declined' | 'too_late' | 'not_digits' | 'unknown' }
  | { result: 'wrong_digits'; tries_left: number }
interface ShareModel {
  name: string
  tools: boolean
}
interface Share {
  on: boolean
  model: string | null
  server: string
  reachable: boolean
  models: ShareModel[]
  context_length: number | null
  warning: string | null
}
interface Awareness {
  on: boolean
  file: string
  problem: string | null
}

const QR_QUIET_CELLS = 2
const QR_PIXELS = 256
const DIGITS_MAX_LEN = 8

// What the person last typed for each waiting device stays on screen until the device is gone.
const outcomes = new Map<number, string>()
let justPaired = ''
let knownPeers: string[] | undefined
let openStaffTab: () => void = () => {}
// What the hosts list last said about each computer, by the name it was paired under.
let hostRows = new Map<string, HostRow>()
let shownPeers: Peer[] = []
let hostsAsked = 0
let askingHosts = false
// What the list of paired devices could not be read for, so the line goes once it can be.
let peersError = ''
const MS_PER_SECOND = 1000
// A computer's state changes over minutes, and asking a sleeping one takes seconds.
const HOSTS_EVERY_MS = 15_000

function drawQr(canvas: HTMLCanvasElement, qr: Qr) {
  const cells = qr.size + QR_QUIET_CELLS * 2
  const scale = Math.max(1, Math.floor(QR_PIXELS / cells))
  canvas.width = cells * scale
  canvas.height = cells * scale
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  const styles = getComputedStyle(document.documentElement)
  ctx.fillStyle = styles.getPropertyValue('--qr-light')
  ctx.fillRect(0, 0, canvas.width, canvas.height)
  ctx.fillStyle = styles.getPropertyValue('--qr-dark')
  qr.rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      if (row[x] === '1') ctx.fillRect((x + QR_QUIET_CELLS) * scale, (y + QR_QUIET_CELLS) * scale, scale, scale)
    }
  })
}

function submitMessage(outcome: Submitted): string {
  if (outcome.result === 'wrong_digits') {
    return outcome.tries_left === 1 ? t('dev_wrong_one') : t('dev_wrong', { n: outcome.tries_left })
  }
  if (outcome.result === 'accepted') return t('dev_accepted')
  if (outcome.result === 'declined') return t('dev_declined')
  if (outcome.result === 'not_digits') return t('dev_not_digits')
  return t('dev_gone')
}

function pendingCard(p: Pending): HTMLElement {
  const box = el('div', '', 'a-card')
  box.append(el('b', t('dev_wants', { name: p.name, id: p.joiner_short })))
  box.append(el('p', t('dev_wants_note'), 'hub-why'))
  const input = el('input', '', 'a-input hub-digits')
  input.type = 'text'
  input.inputMode = 'numeric'
  input.autocomplete = 'off'
  input.maxLength = DIGITS_MAX_LEN
  input.setAttribute('aria-label', t('dev_digits_label', { name: p.name }))
  const note = el('p', outcomes.get(p.id) ?? '', 'hub-why')
  note.setAttribute('role', 'status')
  const send = async () => {
    const outcome = await invoke<Submitted>('pairing_submit', { id: p.id, typed: input.value })
    input.value = ''
    const line = submitMessage(outcome)
    outcomes.set(p.id, line)
    note.textContent = line
    await refreshDevices()
  }
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') void guarded('devices-error', send)
  })
  const row = el('div', '', 'row')
  const decline = button(t('dev_decline'), () =>
    void guarded('devices-error', async () => {
      await invoke('pairing_decline', { id: p.id })
      await refreshDevices()
    }),
  )
  decline.className = 'a-btn compact secondary'
  const pair = button(t('dev_pair'), () => void guarded('devices-error', send))
  pair.className = 'a-btn compact'
  row.append(decline, input, pair)
  box.append(row, note, el('p', t('dev_wants_wait', { time: clock(p.expires_at) }), 'hub-why'))
  return box
}

function renderPending(list: Pending[]) {
  const signature = list.map((p) => [p.id, p.tries_left, outcomes.get(p.id)])
  redraw('pending', signature, () => list.map(pendingCard))
}

async function revokePeer(peer: Peer) {
  const yes = await confirmDialog({
    title: t('dev_remove_title', { name: peer.name }),
    body: t('dev_remove_body'),
    keep: t('dev_remove_keep'),
    act: t('dev_remove_act'),
    danger: true,
  })
  if (!yes) return
  try {
    const done = await invoke<{ revoked: boolean; claude_warning: string | null }>('pairing_revoke', { id: peer.id })
    justPaired = ''
    if (done.claude_warning) toast(t('dev_removed_warn', { name: peer.name, warning: done.claude_warning }), t('dev_open_helpers'), openStaffTab)
    else toast(t('dev_removed', { name: peer.name }))
  } catch (e) {
    $('devices-error').textContent = t('dev_remove_failed', { name: peer.name, error: message(e) })
  }
  await refreshDevices()
}

const nowSeconds = () => Math.floor(Date.now() / MS_PER_SECOND)

function seenWords(peer: Peer): string {
  if (peer.last_seen_at === null) return t('dev_row_never', { id: peer.short_id })
  return t('dev_row', { id: peer.short_id, seen: agoWords(peer.last_seen_at, nowSeconds()) })
}

/** Says which links the Lockbox sends logins over. Nothing until there was a connection to judge. */
function linkWords(safe: boolean | null): string {
  if (safe === null) return ''
  return ` · ${t(safe ? 'dev_link_safe' : 'dev_link_old')}`
}

function peerRow(peer: Peer): HTMLElement {
  const item = el('div', '', 'a-li')
  const label = el('div', '', 'a-li-main')
  const known = hostRows.get(peer.name)
  const words = known ? hostStateWords(known.state, known.last_seen, nowSeconds()) : null
  // The state says when it was seen, so the line under the name does not say it again.
  label.append(el('b', peer.name), el('span', (words ? peer.short_id : seenWords(peer)) + linkWords(peer.quantum_safe)))
  const remove = button(t('dev_remove'), () => void guarded('devices-error', () => revokePeer(peer)))
  remove.className = 'a-btn compact quiet'
  if (words) item.append(label, el('span', words.text, `a-state ${words.tone}`), remove)
  else item.append(label, remove)
  return item
}

function renderPeers(peers: Peer[]) {
  if (knownPeers) {
    const fresh = peers.find((p) => !knownPeers!.includes(p.id))
    if (fresh) justPaired = t('dev_just_paired', { name: fresh.name, id: fresh.short_id })
  }
  knownPeers = peers.map((p) => p.id)
  shownPeers = peers
  $('just-paired').textContent = justPaired
  show('just-paired', justPaired !== '')
  // The words themselves, so a time that reads the same draws nothing.
  const words = peers.map((p) => {
    const known = hostRows.get(p.name)
    return [p.id, p.name, known ? hostStateWords(known.state, known.last_seen, nowSeconds()) : seenWords(p)]
  })
  redraw('peers', words, () => peers.map(peerRow))
  $('peers-empty').hidden = peers.length > 0
}

function sharedRow(title: string, note: string, tag: string, warn = false): HTMLElement {
  const row = el('div', '', 'a-li')
  const label = el('div', '', 'a-li-main')
  label.append(el('b', title), el('span', note))
  row.append(label, el('span', tag, warn ? 'a-state needs' : 'a-state'))
  return row
}

function renderForwards(state: Pairing) {
  if (unchanged('forwards', [state.services, state.forwards])) return
  const list = $('forwards')
  list.replaceChildren()
  for (const name of state.services) {
    const words = offeredWords(name)
    list.append(sharedRow(words.title, words.note, t('dev_shared_tag')))
  }
  for (const f of state.forwards) {
    if (f.running_elsewhere) list.append(sharedRow(forwardTitle(f.service), t('dev_port_taken_note'), t('dev_port_taken_tag'), true))
    else list.append(sharedRow(forwardTitle(f.service), forwardNote(f.service), t('dev_shared_tag')))
  }
  $('forwards-block').hidden = false
  if (list.children.length === 0) list.append(el('p', t('dev_nothing_shared'), 'hub-why'))
}

function labelDevices() {
  const text: Record<string, StringKey> = {
    'devices-off-title': 'dev_off_title',
    'devices-off-state': 'dev_off_state',
    'devices-off-note': 'dev_off_note',
    'devices-on': 'dev_switch_on',
    'devices-on-title': 'dev_on_title',
    'devices-on-state': 'dev_on_state',
    'show-code': 'dev_show_code',
    'devices-off-btn': 'dev_switch_off',
    'ticket-title': 'dev_code_title',
    'ticket-note': 'dev_code_note',
    'copy-link': 'dev_copy_link',
    'cancel-ticket': 'dev_stop_pairing',
    'ticket-waiting': 'dev_code_waiting',
    'forwards-title': 'dev_shared_title',
    'peers-title': 'dev_paired_title',
    'peers-empty': 'dev_none',
    'relay-title': 'dev_relay_title',
    'relay-note': 'dev_relay_note',
    'relay-state': 'dev_relay_none',
  }
  for (const [id, key] of Object.entries(text)) $(id).textContent = t(key)
}

// The hosts probe can take seconds (a sleeping computer times out), so it never holds the list:
// the peers draw at once and are redrawn when the states arrive. One question at a time.
async function refreshHostStates() {
  if (askingHosts || Date.now() - hostsAsked < HOSTS_EVERY_MS) return
  askingHosts = true
  try {
    const answer = await invoke<{ hosts?: HostRow[] }>('hub_read', { what: { kind: 'hosts' } })
    hostRows = new Map((answer.hosts ?? []).map((h) => [h.host, h]))
    renderPeers(shownPeers)
  } catch {
    // HQ not answering leaves the peers as they were: no state is better than a wrong one.
  } finally {
    askingHosts = false
    hostsAsked = Date.now()
  }
}

export async function refreshDevices() {
  const state = await invoke<Pairing>('pairing_snapshot')
  $('devices-off').hidden = state.running
  $('devices-on-block').hidden = !state.running
  if (state.host) $('devices-on-note').textContent = t('dev_on_note', { name: state.host.name, id: state.host.short_id })
  const ticket = $('ticket')
  ticket.hidden = !state.ticket
  if (state.ticket) {
    $('ticket-link').textContent = state.ticket.link
    $('ticket-until').textContent = t('dev_code_until', { time: clock(state.ticket.expires_at) })
    if (state.ticket.qr && !unchanged('qr', state.ticket.link)) drawQr($<HTMLCanvasElement>('qr'), state.ticket.qr)
  }
  renderForwards(state)
  renderPending(state.pending)
  renderPeers(state.peers)
  const said = $('devices-error')
  if (state.peers_error) said.textContent = state.peers_error
  else if (peersError && said.textContent === peersError) said.textContent = ''
  peersError = state.peers_error ?? ''
  void refreshHostStates()
}

function renderShare(share: Share) {
  $('share-on').setAttribute('aria-checked', String(share.on))
  const select = $<HTMLSelectElement>('share-model')
  select.replaceChildren()
  const chosen = share.model ?? share.models[0]?.name ?? null
  for (const m of share.models) {
    const option = el('option', m.tools ? m.name : `${m.name} (no tool calls)`)
    option.value = m.name
    option.selected = m.name === chosen
    select.append(option)
  }
  select.hidden = share.models.length === 0
  const context = share.context_length ? `, ${share.context_length} tokens of context` : ''
  $('share-state').textContent = !share.reachable
    ? ''
    : share.on
      ? `Sharing ${chosen ?? 'the first model'} from ${share.server}${context}.`
      : `Not shared. Ollama answers at ${share.server}.`
  $('share-warning').textContent = share.warning ?? ''
}

// A probe can take seconds; only the newest one may draw, so an older answer never undoes a toggle.
let shareAsked = 0
let shareShown: Share | null = null

export async function refreshShare() {
  const asked = ++shareAsked
  const share = await invoke<Share>('share_status')
  if (asked !== shareAsked) return
  shareShown = share
  renderShare(share)
}

async function saveShare(flip: boolean) {
  const shown = $('share-on').getAttribute('aria-checked') === 'true'
  const on = flip ? !shown : shown
  // With Ollama away the list is empty: keep the model chosen before rather than clearing it.
  const model = $<HTMLSelectElement>('share-model').value || shareShown?.model || null
  shareAsked++
  await invoke('share_set', { on, model })
  toast(on ? "Sharing this computer's model." : 'Stopped sharing.')
  await refreshShare()
}

async function refreshAwareness() {
  const a = await invoke<Awareness>('awareness_status')
  $('aware-on').setAttribute('aria-checked', String(a.on))
  $('aware-state').textContent = a.on ? `On, in ${a.file}.` : `Off. It would change ${a.file}.`
  $('aware-warning').textContent = a.problem ?? ''
}

async function saveAwareness() {
  const on = $('aware-on').getAttribute('aria-checked') !== 'true'
  await invoke('awareness_set', { on })
  toast(on ? 'Claude Code sessions will hear about the other agents in their space.' : 'Turned off.')
  await refreshAwareness()
}

export function wireDevices(onOpenStaff: () => void) {
  openStaffTab = onOpenStaff
  const pairing = (id: string, command: string) =>
    onPress(id, 'devices-error', async () => {
      await invoke(command)
      await refreshDevices()
    })
  onPress('devices-on', 'devices-error', async () => {
    try {
      await invoke('pairing_start')
    } catch (e) {
      $('devices-error').textContent = t('dev_on_failed', { error: message(e) })
      return
    }
    await refreshDevices()
  })
  pairing('devices-off-btn', 'pairing_stop')
  pairing('show-code', 'pairing_begin')
  pairing('cancel-ticket', 'pairing_cancel')
  onPress('copy-link', 'devices-error', () => copy($('ticket-link').textContent ?? ''))
  onPress('aware-on', 'aware-warning', saveAwareness)
  onPress('share-on', 'share-warning', () => saveShare(true))
  $('share-model').addEventListener('change', () => guarded('share-warning', () => saveShare(false)))
  onPress('share-check', 'share-warning', refreshShare)
  labelDevices()
  void guarded('aware-warning', refreshAwareness)
}
