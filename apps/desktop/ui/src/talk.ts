// The talk window's entry: the page over the real app.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { startPage } from './talk/page'
import type { Backend, Push } from './talk/types'

const app: Backend = {
  status: () => invoke('talk_status'),
  fetch: () => invoke('talk_fetch'),
  stopFetching: () => invoke('talk_stop_fetching'),
  choose: (voice, ears, listening) => invoke('talk_choose', { voice, ears, listening }),
  lend: (on) => invoke('talk_lend', { on }),
  begin: () => invoke('talk_begin'),
  act: (act) => invoke('talk_act', { act }),
  forget: () => invoke('talk_forget'),
  openHq: (waiting) => invoke('talk_open_hq', { waiting }),
  onPush: (handler) => void listen<Push>('talk-event', (e) => handler(e.payload)),
}

startPage(app)
