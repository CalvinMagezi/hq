// The Update control's backend: the app's update commands and the menu's Check for Updates.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { UpdateBackend } from './update'

export const tauriUpdates: UpdateBackend = {
  status: () => invoke('update_status'),
  check: () => invoke('update_check'),
  seen: () => invoke('update_seen'),
  apply: (force) => invoke('update_apply', { force }),
  versions: () => invoke('update_versions'),
  onVersions: (handler) => listen('update-versions', () => handler()),
  onCheck: (handler) => listen('update-check', () => handler()),
}
