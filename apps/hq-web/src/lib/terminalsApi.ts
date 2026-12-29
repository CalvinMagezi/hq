// The Terminals page's side of `crates/hq-web/src/terminals_api.rs`: the owner's terminals on each
// computer, what one of them printed since last asked, and what the owner types back.
import { hqFetch, hqJson, readJson } from './hqAuth'

export interface TerminalRow {
  host: string
  pane: string
  /** A tab of the desktop app, not a terminal of the computer's host. */
  desk: boolean
  floor: string | null
  /** The program in it: a coding tool, another program, or `shell`. */
  running: string
  folder: string
  tab_name?: string
  status?: string
  title?: string
}

export interface TerminalComputer {
  host: string
  reachable: boolean
  note?: string
  terminals: TerminalRow[]
}

/** Which terminal a request is about. */
export interface TerminalRef {
  host: string
  pane: string
  desk: boolean
}

export interface ViewReply {
  /** Changes when another program takes the name, so the screen is painted again. */
  stream: number
  /** The place reached in all the program printed, sent back with the next request. */
  next: number
  rows: number
  cols: number
  /** The whole screen, in base64, when what was asked for is not held any more. */
  paint: { scrollback: string; screen: string } | null
  /** What was printed since, in base64. */
  output: string
  exit: number | null
}

export interface ViewAsk {
  stream?: number
  from?: number
  rows?: number
  cols?: number
  wait_ms: number
}

const at = (ref: TerminalRef, action: string) => `/api/terminals/${encodeURIComponent(ref.host)}/${action}`
const which = (ref: TerminalRef) => ({ pane: ref.pane, desk: ref.desk })

export const fetchTerminals = () => hqJson<{ computers: TerminalComputer[] }>('/api/terminals')

const post = (body: unknown, extra: RequestInit = {}): RequestInit => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body), ...extra })

/** Held by the computer until there is something new, so `signal` ends a wait that is not wanted. */
export async function viewTerminal(ref: TerminalRef, ask: ViewAsk, signal: AbortSignal): Promise<ViewReply> {
  return readJson<ViewReply>(await hqFetch(at(ref, 'view'), post({ ...which(ref), ...ask }, { signal })))
}

export const typeInTerminal = (ref: TerminalRef, text: string) => hqJson<unknown>(at(ref, 'input'), 'POST', { ...which(ref), text })

/** `keepalive` lets the last size be given back while the page is closing. */
export async function resizeTerminal(ref: TerminalRef, rows: number, cols: number, keepalive = false): Promise<void> {
  await readJson<unknown>(await hqFetch(at(ref, 'resize'), post({ ...which(ref), rows, cols }, { keepalive })))
}

export const openTerminal = (host: string) => hqJson<{ pane: string; desk: boolean; folder: string }>(`/api/terminals/${encodeURIComponent(host)}/open`, 'POST', {})
