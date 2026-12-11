// The Update control's backend: the app's update commands and the menu's Check for Updates.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Moved, UpdateBackend } from './update'

export const tauriUpdates: UpdateBackend = {
  status: () => invoke('update_status'),
  check: () => invoke('update_check'),
  seen: () => invoke('update_seen'),
  apply: (force, whenIdle) => invoke('update_apply', { force, whenIdle: whenIdle ?? false }),
  cancelIdle: () => invoke('update_cancel_idle'),
  versions: () => invoke('update_versions'),
  restartHost: () => invoke<Moved>('update_restart_host'),
  openChat: () => invoke('workspace_show', { view: 'web:/chat' }),
  copy: async (text) => {
    try {
      await navigator.clipboard.writeText(text)
      return true
    } catch {
      // Some windows refuse the clipboard API; a hidden box and the old copy command still work.
      const box = document.createElement('textarea')
      box.value = text
      box.style.position = 'fixed'
      box.style.opacity = '0'
      document.body.append(box)
      box.select()
      const ok = document.execCommand('copy')
      box.remove()
      return ok
    }
  },
  onVersions: (handler) => listen('update-versions', () => handler()),
  onCheck: (handler) => listen('update-check', () => handler()),
}
