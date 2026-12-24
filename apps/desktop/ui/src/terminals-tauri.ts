// The real backend: Tauri commands and events.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Backend } from './terminals/api'
import type { PaneEvent } from './terminals/types'

export const tauriBackend: Backend = {
  start: () => invoke('terminals_start'),
  view: () => invoke('terminals_view'),
  act: (action) => invoke('terminals_act', { action }),
  open: (pane, rows, cols) => invoke('terminal_open', { pane, rows, cols }),
  input: (pane, data) => invoke('terminal_input', { pane, data }),
  resize: (pane, rows, cols) => invoke('terminal_resize', { pane, rows, cols }),
  detach: (pane) => invoke('terminal_detach', { pane }),
  complete: (typed) => invoke('terminals_complete', { typed }),
  chooseFolder: () => invoke('terminals_choose_folder'),
  reveal: (space) => invoke('terminals_reveal', { space }),
  openUrl: (url) => invoke('terminals_open_url', { url }),
  changes: (pane) => invoke('desk_changes', { pane }),
  onDrop: (handler) =>
    listen<{ paths: string[]; position: { x: number; y: number } }>('tauri://drag-drop', (e) => {
      // The shell reports physical pixels; the page thinks in CSS pixels.
      const scale = window.devicePixelRatio || 1
      handler(e.payload.paths, e.payload.position.x / scale, e.payload.position.y / scale)
    }),
  setSidebar: (width) => invoke('workspace_sidebar', { width }),
  show: (view) => invoke('workspace_show', { view }),
  current: () => invoke('workspace_current'),
  mods: () => invoke('mods_view'),
  setMod: (id, on) => invoke('mods_set', { id, on }),
  onPane: (handler) => listen<PaneEvent>('terminal-event', (e) => handler(e.payload)),
  onCommand: (handler) => listen<string>('terminals-command', (e) => handler(e.payload)),
  onView: (handler) => listen<string>('view-changed', (e) => handler(e.payload)),
  onFront: (handler) => listen<boolean>('window-front', (e) => handler(e.payload)),
  hubRead: (what) => invoke('hub_read', { what }),
  agentUsage: (agent) => invoke('agent_usage', { agent }),
  hubAsk: (question, screen, label) => invoke('hub_ask', { question, screen, label }),
  onWaiting: (handler) => listen<number>('web-waiting', (e) => handler(Number(e.payload) || 0)),
}
