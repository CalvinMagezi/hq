import { describe, expect, test } from 'bun:test'
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { t } from '~/strings'
import { isHubResponse, isPhoneHubResponse } from './hubWindow'
import { monthKey } from './dataUsed'
import { DEFAULT_PUSH_PREFS, subscribeBody } from './webPush'
import {
  LANDING_PATH,
  ageWords,
  backupNeedsLook,
  formatSize,
  githubTrail,
  hashRedirect,
  liteNotice,
  pickCard,
  settingsGroups,
  allSettingsGroups,
  relatedRows,
  RELATED,
  type BackupStatus,
} from './settingsGroups'

const src = join(import.meta.dir, '..')
const read = (p: string) => readFileSync(join(src, p), 'utf8')
const HERE = { lite: false, hub: false }
const status = (over: Partial<BackupStatus>): BackupStatus => ({ configured: true, last_ok_at: null, failed: false, overdue: false, ...over })

describe('the short Settings list (the board, 2026-12-06)', () => {
  test("Home lists six groups, with the work one (the door to Tasks and Helpers) among them", () => {
    expect(settingsGroups(HERE).map((g) => t(g.label))).toEqual(['Chats and devices', t('group_work'), 'AI and money', 'This browser', 'Safety', 'Your data'])
  })

  test('Home rows are the short list, and the Claude connector is gone (W34)', () => {
    const rows = settingsGroups(HERE).flatMap((g) => g.rows.map((r) => t(r.label)))
    expect(rows).toEqual([
      'Other devices',
      'Tasks', 'Helpers', 'Computer screens', 'Computer terminals', 'Send to devices',
      'AI service and keys',
      'Notifications', 'Time zone', 'Install and version', 'Data used', 'Sign out this browser',
      'What HQ may do', 'Folders helpers may use', 'Access', 'Lockbox', 'Apps that read notes', 'Activity',
      'Backup and about',
    ])
    expect(JSON.stringify(settingsGroups(HERE))).not.toMatch(/claude/i)
  })

  test('search still knows every page that left Home, and every old page hangs off a row that is on Home', () => {
    const all = allSettingsGroups(HERE).flatMap((g) => g.rows.map((r) => r.id))
    for (const id of ['work_tasks', 'work_reminders', 'work_helpers', 'spending', 'chat', 'messaging', 'github', 'memory']) expect(all).toContain(id)
    const shown = new Set(settingsGroups(HERE).flatMap((g) => g.rows.map((r) => r.id)))
    const related = Object.values(RELATED).flatMap((r) => r.ids)
    for (const id of ['spending', 'chat', 'messaging', 'github', 'memory', 'work_reminders']) expect(related).toContain(id)
    expect(related.some((id) => shown.has(id))).toBe(false)
    expect(relatedRows('keys', HERE).map((r) => r.id)).toEqual(['spending'])
    expect(relatedRows('devices', HERE).map((r) => r.id)).toEqual(['chat', 'messaging', 'github'])
    expect(relatedRows('safety', HERE).map((r) => r.id)).toEqual(['memory', 'work_reminders'])
  })

  test('a wide /settings lands on Notifications', () => {
    expect(LANDING_PATH).toBe('/settings/browser')
  })

  test('Lite keeps This browser and Other devices (H8)', () => {
    const rows = settingsGroups({ lite: true, hub: false }).flatMap((g) => g.rows.map((r) => r.id))
    // No chat row: Lite runs no chats.
    expect(rows).toEqual(['devices', 'work_tasks', 'work_reminders', 'notifications', 'time', 'version', 'data', 'signout'])
  })

  test('the HQ window reads "This window" and has no Install and version (H9, B11)', () => {
    const groups = settingsGroups({ lite: false, hub: true })
    const win = groups.find((g) => g.id === 'browser')!
    expect(t(win.label)).toBe('This window')
    expect(win.rows.map((r) => r.id)).not.toContain('version')
    expect(t(win.rows.at(-1)!.label)).toBe('Sign out this window')
  })

  test('the hub header is read as written', () => {
    expect(isHubResponse(new Headers({ 'x-hq-window': 'hub' }))).toBe(true)
    expect(isHubResponse(new Headers())).toBe(false)
  })

  test('only the HQ window can say it shows a phone', () => {
    expect(isPhoneHubResponse(new Headers({ 'x-hq-window': 'hub', 'x-hq-hub': 'phone' }))).toBe(true)
    expect(isPhoneHubResponse(new Headers({ 'x-hq-window': 'hub' }))).toBe(false)
    expect(isPhoneHubResponse(new Headers({ 'x-hq-hub': 'phone' }))).toBe(false)
  })
})

describe('addresses (check 2, WR28)', () => {
  test('old #hash links go to their section', () => {
    expect(hashRedirect('#keys')).toBe('/settings/keys')
    expect(hashRedirect('clock')).toBe('/settings/time')
    expect(hashRedirect('#session-folders')).toBe('/settings/folders')
    expect(hashRedirect('#nothing')).toBeNull()
  })

  test('in Lite, spending opens This browser with its line (check 7)', () => {
    expect(liteNotice('/settings/spending', true)).toBe('lite_no_spending')
    expect(t('lite_no_spending')).toBe('This HQ is HQ Lite. It has no Spending limits.')
    expect(liteNotice('/settings/keys', true)).toBe('lite_only')
    expect(liteNotice('/settings/browser', true)).toBeNull()
    expect(liteNotice('/settings/spending', false)).toBeNull()
  })
})

describe('notifications per browser (check 3)', () => {
  test('a new subscription asks for both kinds and no details', () => {
    expect(DEFAULT_PUSH_PREFS).toEqual({ needs: true, updates: true, details: false })
    expect(subscribeBody({ endpoint: 'https://push.example.com/a' }, DEFAULT_PUSH_PREFS)).toEqual({
      endpoint: 'https://push.example.com/a',
      kinds: ['needs', 'updates'],
      details: false,
    })
  })

  test('each switch writes its own kind, and details travel with them', () => {
    expect(subscribeBody({}, { needs: true, updates: false, details: true })).toEqual({ kinds: ['needs'], details: true })
    expect(subscribeBody({}, { needs: false, updates: false, details: false }).kinds).toEqual([])
  })
})

describe('the card slot (check 4)', () => {
  test('a newer HQ goes first, then notifications, then backups, else none', () => {
    expect(pickCard({ newerRunning: true, notificationsOff: true, backupNeedsLook: true })).toBe('newer')
    expect(pickCard({ newerRunning: false, notificationsOff: true, backupNeedsLook: true })).toBe('notif_off')
    expect(pickCard({ newerRunning: false, notificationsOff: false, backupNeedsLook: true })).toBe('backups')
    expect(pickCard({ newerRunning: false, notificationsOff: false, backupNeedsLook: false })).toBeNull()
  })
})

describe('the shell (check 5)', () => {
  test('the header shows the clock again, on the owner\'s ask, and the rail has no Usage', () => {
    expect(existsSync(join(src, 'components/HeaderClock.tsx'))).toBe(true)
    expect(read('routes/__root.tsx')).toContain('<HeaderClock />')
    expect(read('components/AppRail.tsx')).not.toMatch(/Usage|\/usage/)
  })

  test('the Inbox has no push button and the chat header no bell', () => {
    expect(existsSync(join(src, 'components/notifications/PushToggle.tsx'))).toBe(false)
    expect(read('routes/inbox.tsx')).not.toContain('PushToggle')
    expect(read('components/chat/ChatView.tsx')).not.toMatch(/replyAlerts|BellOff/)
  })

  test('Settings keeps no line about the claude.ai connector (W34)', () => {
    expect(read('routes/settings.tsx')).not.toMatch(/connector/i)
  })
})

describe('data and backup (check 6)', () => {
  test('Data used reads "{N} MB this month in this browser"', () => {
    expect(t('data_used_row', { size: formatSize(120 * 1024 * 1024) })).toBe('120 MB this month in this browser')
    expect(formatSize(0.4 * 1024 * 1024)).toBe('0.4 MB')
    expect(formatSize(80 * 1024)).toBe('80 KB')
  })

  test('the counter starts over on the 1st, in the display zone', () => {
    const edge = new Date('2026-10-31T22:30:00Z')
    expect(monthKey(edge, 'UTC')).toBe('2026-10')
    expect(monthKey(edge, 'Africa/Nairobi')).toBe('2026-11')
  })

  test('no backup route: grey words and no card', () => {
    expect(backupNeedsLook(null)).toBe(false)
    expect(t('backup_not_reported')).toBe('Backups are set up where HQ runs.')
  })

  test('only failed or overdue turns it amber', () => {
    expect(backupNeedsLook(status({ last_ok_at: '2026-11-05T10:00:00Z' }))).toBe(false)
    expect(backupNeedsLook(status({ overdue: true }))).toBe(true)
    expect(backupNeedsLook(status({ failed: true }))).toBe(true)
    expect(backupNeedsLook(status({ configured: false, failed: true }))).toBe(false)
  })

  test('the overdue card says how old the last backup is', () => {
    const now = new Date('2026-11-05T12:00:00Z').getTime()
    const age = ageWords('2026-11-02T00:00:00Z', now)
    expect(age).toBe('3 d')
    expect(t('card_backups_body', { age })).toBe('Last backup 3 d ago. A new one should be made every 24 hours.')
    expect(ageWords('2026-11-05T09:00:00Z', now)).toBe('3 h')
  })
})

import { trailNotifKey } from './settingsGroups'
import { inInboxTab } from './notificationsApi'

describe('rows say what this browser really does', () => {
  test('the Notifications row says off while this browser receives nothing, whatever the switches', () => {
    expect(trailNotifKey({ needs: true, updates: true }, false)).toBe('trail_notif_none')
    expect(trailNotifKey({ needs: true, updates: true }, true)).toBe('trail_notif_both')
    expect(trailNotifKey({ needs: false, updates: true }, true)).toBe('trail_notif_updates')
  })

  test('Needs you holds only what waits for an answer; updates go to Updates', () => {
    const ask = { state: 'pending', kind: 'action_needed' } as const
    const news = { state: 'pending', kind: 'value_item' } as const
    const done = { state: 'dismissed', kind: 'value_item' } as const
    expect([inInboxTab(ask, 'pending'), inInboxTab(ask, 'all'), inInboxTab(ask, 'resolved')]).toEqual([true, false, false])
    expect([inInboxTab(news, 'pending'), inInboxTab(news, 'all')]).toEqual([false, true])
    expect(inInboxTab(done, 'resolved')).toBe(true)
  })
})

describe('the GitHub row says where the connection stands', () => {
  test('connected names the owner; a step that is left shows amber', () => {
    expect(githubTrail(null)).toBeNull()
    expect(githubTrail({ standing: 'connected', owner: 'octo' })).toEqual({ key: 'github_connected_as', owner: 'octo', needsLook: false })
    expect(githubTrail({ standing: 'not_connected', owner: null })).toEqual({ key: 'trail_github_off', needsLook: false })
    expect(githubTrail({ standing: 'needs_install', owner: 'octo' })?.needsLook).toBe(true)
    expect(githubTrail({ standing: 'reconnect', owner: 'octo' })?.needsLook).toBe(true)
  })

  test('the row opens its own Settings page, not Helpers', () => {
    const row = allSettingsGroups(HERE).flatMap((g) => g.rows).find((r) => r.id === 'github')
    expect(row?.path).toBe('/settings/github')
    expect(allSettingsGroups({ lite: true, hub: false }).flatMap((g) => g.rows).some((r) => r.id === 'github')).toBe(false)
  })
})

test('the sites HQ reads without asking live on the Access page, not on Safety', () => {
  const routes = readFileSync(join(import.meta.dir, '..', 'components', 'settings', 'SettingsPages.tsx'), 'utf8')
  expect(routes).toMatch(/sites=\{<TrustedSites \/>\}/)
  expect(routes).not.toMatch(/tab === 'safety' && <TrustedSites/)
})
