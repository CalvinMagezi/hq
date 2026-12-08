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
  setSidebar: (width) => invoke('workspace_sidebar', { width }),
  show: (view) => invoke('workspace_show', { view }),
  mods: () => invoke('mods_view'),
  setMod: (id, on) => invoke('mods_set', { id, on }),
  onPane: (handler) => listen<PaneEvent>('terminal-event', (e) => handler(e.payload)),
  onCommand: (handler) => listen<string>('terminals-command', (e) => handler(e.payload)),
  onView: (handler) => listen<string>('view-changed', (e) => handler(e.payload)),
}
