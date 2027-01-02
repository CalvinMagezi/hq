// The six Settings groups in the phone's order, the card slot and the rules around them (web wave 1 spec 06).

import type { StringKey } from '~/strings'

export type SettingsPath =
  | '/settings/browser'
  | '/settings/time'
  | '/settings/version'
  | '/settings/data'
  | '/settings/chat'
  | '/settings/keys'
  | '/settings/messaging'
  | '/settings/devices'
  | '/settings/github'
  | '/settings/spending'
  | '/settings/safety'
  | '/settings/folders'
  | '/settings/access'
  | '/settings/apps'
  | '/settings/lockbox'
  | '/settings/memory'
  | '/settings/backup'

export interface SettingsRowDef {
  id: string
  label: StringKey
  /** Null for a row that acts instead of opening a page (Sign out this browser). */
  path: SettingsPath | '/activity' | '/screen' | '/terminals' | '/send' | '/helpers' | '/tasks' | '/goals' | '/reminders' | null
}

export interface SettingsGroupDef {
  id: 'work' | 'money' | 'chats' | 'browser' | 'safety' | 'data'
  label: StringKey
  rows: SettingsRowDef[]
}

/** The page `/settings` opens on a wide screen, so it is the same section every time (W37). */
export const LANDING_PATH: SettingsPath = '/settings/browser'

const LITE_PATHS: SettingsPath[] = ['/settings/browser', '/settings/time', '/settings/version', '/settings/data', '/settings/devices']

export interface WhereHqRuns {
  lite: boolean
  hub: boolean
}

/**
 * Every row Settings can open, in the old six groups. Home no longer lists them all (see `settingsGroups`), but search still does, so a page that
 * moved is found by its name. Lite and the HQ window drop what does not apply.
 */
export function allSettingsGroups({ lite, hub }: WhereHqRuns): SettingsGroupDef[] {
  const browser: SettingsRowDef[] = [
    { id: 'notifications', label: 'row_notifications', path: '/settings/browser' },
    { id: 'time', label: 'row_time_zone', path: '/settings/time' },
    ...(hub ? [] : [{ id: 'version', label: 'row_install_version', path: '/settings/version' } as SettingsRowDef]),
    { id: 'data', label: 'row_data_used', path: '/settings/data' },
    { id: 'signout', label: hub ? 'row_sign_out_window' : 'row_sign_out_browser', path: null },
  ]
  const groups: SettingsGroupDef[] = [
    {
      // Tasks and Helpers are where HQ and its agents work. They are off the bar, and this is
      // the door for a person who wants to look in.
      id: 'work',
      label: 'group_work',
      rows: [
        { id: 'work_tasks', label: 'row_work_tasks', path: '/tasks' },
        { id: 'work_goals', label: 'row_work_goals', path: '/goals' },
        { id: 'work_reminders', label: 'row_work_reminders', path: '/reminders' },
        { id: 'work_helpers', label: 'row_work_helpers', path: '/helpers' },
        { id: 'work_screen', label: 'row_work_screen', path: '/screen' },
        { id: 'work_terminals', label: 'row_work_terminals', path: '/terminals' },
        { id: 'work_send', label: 'row_work_send', path: '/send' },
      ],
    },
    {
      id: 'money',
      label: 'group_money',
      rows: [
        { id: 'keys', label: 'row_ai_keys', path: '/settings/keys' },
        { id: 'spending', label: 'row_spending', path: '/settings/spending' },
      ],
    },
    {
      id: 'chats',
      label: 'group_chats',
      rows: [
        { id: 'chat', label: 'row_chat', path: '/settings/chat' },
        { id: 'messaging', label: 'row_messaging', path: '/settings/messaging' },
        { id: 'devices', label: 'row_other_devices', path: '/settings/devices' },
        { id: 'github', label: 'row_github', path: '/settings/github' },
      ],
    },
    { id: 'browser', label: hub ? 'group_window' : 'group_browser', rows: browser },
    {
      id: 'safety',
      label: 'group_safety',
      rows: [
        { id: 'safety', label: 'row_safety', path: '/settings/safety' },
        { id: 'folders', label: 'row_folders', path: '/settings/folders' },
        { id: 'access', label: 'row_access', path: '/settings/access' },
        { id: 'lockbox', label: 'row_lockbox', path: '/settings/lockbox' },
        { id: 'app_notes', label: 'row_app_notes', path: '/settings/apps' },
        { id: 'activity', label: 'row_activity', path: '/activity' },
        { id: 'memory', label: 'row_memory', path: '/settings/memory' },
      ],
    },
    { id: 'data', label: 'group_data', rows: [{ id: 'backup', label: 'row_backup', path: '/settings/backup' }] },
  ]
  // Lite keeps its tasks and runs no helpers.
  if (lite) {
    const work = groups.find((g) => g.id === 'work')!
    work.rows = work.rows.filter((r) => r.id === 'work_tasks' || r.id === 'work_reminders')
    // Lite runs no chats, so there is nothing to set about them.
    const chats = groups.find((g) => g.id === 'chats')!
    chats.rows = chats.rows.filter((r) => r.id !== 'chat')
  }
  if (!lite) return groups
  return groups
    .map((g) => ({ ...g, rows: g.rows.filter((r) => r.path === null || r.path === '/tasks' || r.path === '/reminders' || LITE_PATHS.includes(r.path as SettingsPath)) }))
    .filter((g) => g.rows.length > 0)
}

/** The rows Home lists: the short screen. The rest hang off these pages (see `relatedRows`) or are found by search. */
const SHOWN = new Set(['work_tasks', 'work_helpers', 'work_screen', 'work_terminals', 'work_send', 'devices', 'keys', 'notifications', 'time', 'version', 'data', 'signout', 'safety', 'folders', 'access', 'lockbox', 'app_notes', 'activity', 'backup'])

/** Lite has no other door to its tasks and reminders, so Lite keeps both on Home. */
const LITE_SHOWN = new Set(['work_reminders'])

/** The groups on Home, in the phone's order, with the web's own group among them. Lite and the HQ window drop what does not apply. */
export function settingsGroups(where: WhereHqRuns): SettingsGroupDef[] {
  const groups = allSettingsGroups(where)
    .map((g) => ({ ...g, rows: g.rows.filter((r) => SHOWN.has(r.id) || (where.lite && LITE_SHOWN.has(r.id))) }))
    .filter((g) => g.rows.length > 0)
  // Connecting a device stays the first thing on the list.
  return [...groups.filter((g) => g.id === 'chats'), ...groups.filter((g) => g.id !== 'chats')]
}

/** Pages that left Home, listed at the bottom of the page that holds them so each stays one tap away. */
export const RELATED: Record<string, { title: StringKey; ids: string[] }> = {
  keys: { title: 'settings_related_money', ids: ['spending'] },
  devices: { title: 'settings_related_devices', ids: ['chat', 'messaging', 'github'] },
  safety: { title: 'settings_label_does_by_itself', ids: ['memory', 'work_reminders'] },
}

/** The rows `RELATED` names for one page, in order; a row this HQ does not have (Lite) is left out. */
export function relatedRows(page: keyof typeof RELATED, where: WhereHqRuns): SettingsRowDef[] {
  const all = allSettingsGroups(where).flatMap((g) => g.rows)
  return RELATED[page].ids.flatMap((id) => all.filter((r) => r.id === id))
}

/** In Lite, a page that HQ Lite lacks opens This browser with a line saying so (WR2, WR28). */
export function liteNotice(path: string, lite: boolean): StringKey | null {
  if (!lite || LITE_PATHS.includes(path as SettingsPath)) return null
  return path === '/settings/spending' ? 'lite_no_spending' : 'lite_only'
}

/** Where each old `#section` link goes now. */
const HASH_PATHS: Record<string, SettingsPath> = {
  clock: '/settings/time',
  keyboard: '/settings/chat',
  devices: '/settings/devices',
  'chat-apps': '/settings/messaging',
  model: '/settings/keys',
  backends: '/settings/keys',
  keys: '/settings/keys',
  credits: '/settings/spending',
  spend: '/settings/spending',
  limits: '/settings/safety',
  safety: '/settings/safety',
  agents: '/settings/safety',
  integrations: '/settings/safety',
  'session-folders': '/settings/folders',
}

export function hashRedirect(hash: string): SettingsPath | null {
  return HASH_PATHS[hash.replace(/^#/, '')] ?? null
}

/** The settings pages are a list and a detail from this width up (1024 px). */
export const WIDE_MIN_PX = 1024

export interface BackupStatus {
  configured: boolean
  last_ok_at: string | null
  failed: boolean
  overdue: boolean
}

/** Amber only when HQ itself reports failed or overdue (B10); an HQ without the route reports nothing. */
export function backupNeedsLook(status: BackupStatus | null): boolean {
  return Boolean(status && status.configured && (status.failed || status.overdue))
}

/** "20 min", "3 h", "3 d": the age of `iso` at `now`, for the sentences that carry one. */
export function ageWords(iso: string, now = Date.now()): string {
  const mins = Math.max(0, Math.floor((now - new Date(iso).getTime()) / 60_000))
  if (mins < 60) return `${mins} min`
  const hours = Math.floor(mins / 60)
  return hours < 48 ? `${hours} h` : `${Math.floor(hours / 24)} d`
}

export type CardId = 'newer' | 'notif_off' | 'backups'

export interface CardInputs {
  newerRunning: boolean
  notificationsOff: boolean
  backupNeedsLook: boolean
}

/** The one card on top: the first that is true, or none. */
export function pickCard(i: CardInputs): CardId | null {
  if (i.newerRunning) return 'newer'
  if (i.notificationsOff) return 'notif_off'
  if (i.backupNeedsLook) return 'backups'
  return null
}

const MB = 1024 * 1024

/** "120 MB", "0.4 MB" or "240 KB". */
export function formatSize(bytes: number): string {
  if (bytes >= 10 * MB) return `${Math.round(bytes / MB)} MB`
  if (bytes >= MB / 10) return `${(bytes / MB).toFixed(1)} MB`
  return `${Math.round(bytes / 1024)} KB`
}

/** The GitHub row's words: who it is connected to, or the step that is left. Null until HQ has answered. */
export interface GithubTrail {
  key: StringKey
  owner?: string
  needsLook: boolean
}

export function githubTrail(link: { standing: string; owner: string | null } | null | undefined): GithubTrail | null {
  if (!link) return null
  if (link.standing === 'connected') return { key: 'github_connected_as', owner: link.owner ?? '', needsLook: false }
  if (link.standing === 'needs_install') return { key: 'trail_github_install', needsLook: true }
  if (link.standing === 'reconnect') return { key: 'trail_github_reconnect', needsLook: true }
  return { key: 'trail_github_off', needsLook: false }
}

/** The Notifications row's words: the two switches only while this browser really receives them. */
export function trailNotifKey(prefs: { needs: boolean; updates: boolean }, pushOn: boolean): StringKey {
  if (!pushOn) return 'trail_notif_none'
  if (prefs.needs) return prefs.updates ? 'trail_notif_both' : 'trail_notif_needs'
  return prefs.updates ? 'trail_notif_updates' : 'trail_notif_none'
}
