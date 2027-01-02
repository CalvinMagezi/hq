import { Link, Outlet, createFileRoute, useLocation, useNavigate } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { ChevronLeft } from 'lucide-react'
import { t, type StringKey } from '~/strings'
import { CardSlot, useBackupStatus, useNotificationsOff } from '~/components/settings/CardSlot'
import { NotificationsPage } from '~/components/settings/NotificationsPage'
import { SettingsHome } from '~/components/settings/SettingsHome'
import { SettingsFind } from '~/components/settings/SettingsFind'
import { readEnterSends } from '~/lib/enterRule'
import { globalSessionsApi } from '~/lib/sessionsApi'
import { fetchTaskCounts } from '~/lib/tasksApi'
import { helpersLine, tasksLine } from '~/lib/workLines'
import { readPaneMode } from '~/lib/paneMode'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { SignOutDialog } from '~/components/settings/BrowserSections'
import { deviceTimeZone, useClockZone, zoneCity } from '~/lib/clock'
import { useHqZone, zonesDiffer } from '~/lib/time'
import { readDataUsed } from '~/lib/dataUsed'
import { startDataCounter } from '~/lib/dataUsage'
import { fetchHello } from '~/lib/hello'
import { useHubPhone, useInHub } from '~/lib/hubWindow'
import { DEFAULT_PUSH_PREFS, getPushState, readPushPrefs } from '~/lib/webPush'
import { LANDING_PATH, WIDE_MIN_PX, ageWords, trailNotifKey, githubTrail, backupNeedsLook, formatSize, hashRedirect, liteNotice, type BackupStatus, type GithubTrail } from '~/lib/settingsGroups'
import { GITHUB_QUERY_KEY, githubApi } from '~/lib/github'

export const Route = createFileRoute('/settings')({
  component: SettingsLayout,
  notFoundComponent: SettingsNotHere,
})

function SettingsNotHere() {
  return (
    <div role="status" className="flex flex-col gap-2">
      <h1 className="a-h1">{t('settings_not_here_title')}</h1>
      <p className="a-body">{t('settings_not_here_body')}</p>
    </div>
  )
}


const PANE_WORD = { card: 'chat_set_pane_card', never: 'chat_set_pane_never' } as const

function backupRowWords(status: BackupStatus | null): string {
  if (!status) return t('backup_not_reported')
  return status.configured && status.last_ok_at ? t('backup_row', { age: ageWords(status.last_ok_at) }) : t('backup_row_none')
}

const TITLES: Record<string, StringKey> = {
  '/settings/chat': 'row_chat',
  '/settings/browser': 'row_notifications',
  '/settings/time': 'row_time_zone',
  '/settings/version': 'row_install_version',
  '/settings/data': 'row_data_used',
  '/settings/keys': 'row_ai_keys',
  '/settings/messaging': 'row_messaging',
  '/settings/devices': 'row_other_devices',
  '/settings/github': 'row_github',
  '/settings/spending': 'row_spending',
  '/settings/safety': 'row_safety',
  '/settings/folders': 'row_folders',
  '/settings/access': 'row_access',
  '/settings/lockbox': 'row_lockbox',
  '/settings/apps': 'row_app_notes',
  '/settings/memory': 'row_memory',
  '/settings/backup': 'row_backup',
}

function useWide(): boolean {
  const [wide, setWide] = useState(false)
  useEffect(() => {
    const q = window.matchMedia(`(min-width: ${WIDE_MIN_PX}px)`)
    const sync = () => setWide(q.matches)
    sync()
    q.addEventListener('change', sync)
    return () => q.removeEventListener('change', sync)
  }, [])
  return wide
}

/** Words at the right of each home row, from what this browser already knows. */
function useTrailing(hub: boolean, phone: boolean, backup: BackupStatus | null, github: GithubTrail | null): Record<string, string> {
  const prefs = useStoredPrefs()
  const pushOn = usePushOn()
  const zone = useClockZone() || deviceTimeZone()
  const hqZone = useHqZone()
  const [used, setUsed] = useState<number | null>(null)
  useEffect(() => {
    startDataCounter()
    setUsed(readDataUsed())
  }, [])
  const notif = trailNotifKey(prefs, pushOn)
  const hello = useQuery({ queryKey: ['hello'], queryFn: ({ signal }) => fetchHello(signal) }).data
  const tasks = useQuery({ queryKey: ['task-counts'], queryFn: fetchTaskCounts, staleTime: 30_000, retry: false }).data
  const helpers = useQuery({ queryKey: ['search', 'helpers'], queryFn: () => globalSessionsApi.list({}), staleTime: 30_000, retry: false }).data
  return {
    notifications: hub ? '' : t(notif),
    time: !hqZone ? zoneCity(zone) : zonesDiffer(hqZone, zone) ? t('tz_row_differ', { city: zoneCity(zone), hq_city: zoneCity(hqZone) }) : t('tz_row_same', { city: zoneCity(zone) }),
    version: hello ? t('trail_version', { version: hello.version }) : '',
    data: phone ? t('data_used_row_window') : used === null ? '' : t('data_used_row', { size: formatSize(used) }),
    signout: t(hub ? 'trail_sign_out_window' : 'trail_sign_out_browser'),
    backup: backupRowWords(backup),
    github: github ? t(github.key, { owner: github.owner ?? '' }) : '',
    chat: t('trail_chat', {
      enter: t(readEnterSends() ?? !window.matchMedia('(pointer: coarse)').matches ? 'chat_set_enter_on' : 'chat_set_enter_off'),
      pane: t(PANE_WORD[readPaneMode()]),
    }),
    work_tasks: tasks ? tasksLine(tasks) : '',
    work_helpers: helpers ? helpersLine(helpers) : '',
  }
}

function usePushOn(): boolean {
  const [on, setOn] = useState(false)
  useEffect(() => {
    getPushState()
      .then((s) => setOn(s === 'on'))
      .catch(() => undefined)
  }, [])
  return on
}

function useStoredPrefs() {
  const [prefs, setPrefs] = useState(DEFAULT_PUSH_PREFS)
  useEffect(() => setPrefs(readPushPrefs()), [])
  return prefs
}

/** The list pane (the four groups and the card slot) beside the open section; one pane on a phone. */
function SettingsLayout() {
  const { pathname, hash } = useLocation()
  const navigate = useNavigate()
  const wide = useWide()
  const lite = useQuery({ queryKey: ['hello'], queryFn: ({ signal }) => fetchHello(signal) }).data?.edition === 'lite'
  const hub = useInHub()
  const phone = useHubPhone()
  const backup = useBackupStatus()
  const notificationsOff = useNotificationsOff()
  const [signingOut, setSigningOut] = useState(false)
  const home = pathname === '/settings' || pathname === '/settings/'

  useEffect(() => {
    const to = hashRedirect(hash)
    if (to) void navigate({ to, replace: true })
    else if (home && wide) void navigate({ to: LANDING_PATH, replace: true })
  }, [hash, home, wide, navigate])

  // Lite has no GitHub integration, so it is never asked.
  const github = githubTrail(useQuery({ queryKey: GITHUB_QUERY_KEY, queryFn: githubApi.status, enabled: !lite, retry: false }).data)
  const trailing = useTrailing(hub, phone, backup, github)
  const needsLook = [
    ...(github?.needsLook ? ['github'] : []),
    ...(backupNeedsLook(backup) ? ['backup'] : []),
    ...(notificationsOff && !wide ? ['notifications'] : []),
  ]
  const notice = liteNotice(pathname, lite)
  const titleKey = notice ? 'row_notifications' : TITLES[pathname]
  const list = (
    <>
      <SettingsFind lite={lite} hub={hub} onSignOut={() => setSigningOut(true)}>
        <CardSlot notificationsOff={notificationsOff} />
        <SettingsHome lite={lite} hub={hub} phone={phone} trailing={{ ...trailing, notifications: notificationsOff && !wide ? t('trail_notif_none') : trailing.notifications }} needsLook={needsLook} onSignOut={() => setSigningOut(true)} />
      </SettingsFind>
    </>
  )
  const detail = (
    <>
      {titleKey && (
        <PaneHead
          title={t(titleKey)}
          back={
            <Link to="/settings" className="a-ib a-back" aria-label={t('settings_back')}>
              <ChevronLeft className="a-ic" aria-hidden="true" />
            </Link>
          }
        />
      )}
      <div className="st-body">
        <div className="a-wrap">
          {notice && (
            <p className="a-body" role="status">
              {t(notice)}
            </p>
          )}
          {notice ? <NotificationsPage /> : <Outlet />}
        </div>
      </div>
    </>
  )
  return (
    <>
      <Panes list={list} detail={detail} showDetail={!home} listLabel={t('settings_title')} detailLabel={titleKey ? t(titleKey) : t('inbox_details')} />
      {signingOut && <SignOutDialog onClose={() => setSigningOut(false)} />}
    </>
  )
}
