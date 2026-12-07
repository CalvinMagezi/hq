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
  onPane: (handler) => listen<PaneEvent>('terminal-event', (e) => handler(e.payload)),
  onCommand: (handler) => listen<string>('terminals-command', (e) => handler(e.payload)),
}
