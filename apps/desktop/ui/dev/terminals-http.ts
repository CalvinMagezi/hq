// A dev-only entry: the Terminals page against `cargo run -p hq-desktop --example terminals_bridge`
// instead of Tauri, so it can be driven in an ordinary browser. Never bundled into the app.
import type { Backend } from '../src/terminals/api'
import { startPage } from '../src/terminals/page'
import type { PaneEvent } from '../src/terminals/types'

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const res = await fetch(`/api/${name}`, { method: 'POST', headers: { 'content-type': 'application/json', 'x-hq-client': 'desktop-dev' }, body: JSON.stringify(args) })
  const body = await res.json()
  if (!res.ok) throw new Error(String(body))
  return body as T
}

const commands = new Set<(c: string) => void>()
;(window as unknown as { hqCommand: (c: string) => void }).hqCommand = (c) => commands.forEach((h) => h(c))

const fronts = new Set<(front: boolean) => void>()
;(window as unknown as { hqFront: (front: boolean) => void }).hqFront = (front) => fronts.forEach((h) => h(front))

const views = new Set<(v: string) => void>()

const backend: Backend = {
  start: () => call('terminals_start'),
  view: () => call('terminals_view'),
  act: (action) => call('terminals_act', { action }),
  open: (pane, rows, cols) => call('terminal_open', { pane, rows, cols }),
  input: (pane, data) => call('terminal_input', { pane, data }),
  resize: (pane, rows, cols) => call('terminal_resize', { pane, rows, cols }),
  detach: (pane) => call('terminal_detach', { pane }),
  complete: (typed) => call('terminals_complete', { typed }),
  chooseFolder: async () => null,
  reveal: async () => undefined,
  openUrl: async (url) => void ((window as unknown as { __opened?: string[] }).__opened ??= []).push(url),
  changes: () => Promise.reject(new Error('not available in the browser bridge')),
  onDrop: async () => () => undefined,
  setSidebar: async (width) => width,
  show: async (view) => views.forEach((h) => h(view)),
  current: async () => 'terminals',
  mods: () => call('mods_view'),
  setMod: (id, on) => call('mods_set', { id, on }),
  onPane: async (handler) => {
    const source = new EventSource('/events')
    source.onmessage = (m) => handler(JSON.parse(m.data) as PaneEvent)
    return () => source.close()
  },
  onCommand: async (handler) => {
    commands.add(handler)
    return () => commands.delete(handler)
  },
  onView: async (handler) => {
    views.add(handler)
    return () => views.delete(handler)
  },
  onFront: async (handler) => {
    fronts.add(handler)
    return () => fronts.delete(handler)
  },
  onWaiting: async () => () => undefined,
  hubRead: async (what) => {
    const sample = (window as unknown as { hqHub?: Record<string, unknown> }).hqHub?.[what.kind]
    if (sample === undefined) throw new Error('the dev bridge does not read HQ')
    return sample
  },
  agentUsage: async () => Promise.reject(new Error('the dev bridge does not read an agent login')),
  hubAsk: async () => Promise.reject(new Error('the dev bridge cannot ask HQ')),
}

startPage(backend)
