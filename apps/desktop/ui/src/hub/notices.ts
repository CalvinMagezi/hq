// Notices controls on the Rules tab.
import { invoke } from '@tauri-apps/api/core'
import { $, guarded } from './dom'

interface Notices {
  level: 'all' | 'needs_only' | 'off'
  sound: boolean
  permission: 'unknown' | 'not_asked' | 'denied' | 'allowed' | 'bare'
  hint: string | null
  waiting: number
}

function hintTitle(permission: Notices['permission']): string {
  if (permission === 'denied') return 'Not allowed by macOS'
  if (permission === 'bare') return 'Run from source'
  return 'Waiting for your answer'
}

export async function refreshNotices() {
  const n = await invoke<Notices>('notices_status')
  $<HTMLSelectElement>('notice-level').value = n.level
  $('notice-sound').setAttribute('aria-checked', String(n.sound))
  $('notice-hint-row').hidden = n.hint === null
  $('notice-hint').textContent = n.hint ?? ''
  $('notice-hint-title').textContent = hintTitle(n.permission)
  // Only a refusal has a place to go; the other two need no button.
  $('notice-settings').hidden = n.permission !== 'denied'
}

async function saveNotices(flipSound: boolean) {
  const level = $<HTMLSelectElement>('notice-level').value
  const shown = $('notice-sound').getAttribute('aria-checked') === 'true'
  await invoke('notices_set', { level, sound: flipSound ? !shown : shown })
  await refreshNotices()
}

export function wireNotices() {
  $('notice-level').addEventListener('change', () => guarded('notice-warning', () => saveNotices(false)))
  $('notice-sound').addEventListener('click', () => guarded('notice-warning', () => saveNotices(true)))
  $('notice-settings').addEventListener('click', () =>
    guarded('notice-warning', async () => {
      await invoke('notices_open_settings')
    }),
  )
  void guarded('notice-warning', refreshNotices)
  // The answer macOS gives changes when the person flips it in System Settings and comes back.
  window.addEventListener('focus', () => void guarded('notice-warning', refreshNotices))
}
