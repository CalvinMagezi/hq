import { answerErrorLine } from '~/lib/inboxCard'
import { useState, useEffect, useMemo, useCallback, useRef } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useHQStore } from '~/store/hqStore'
import {
  fetchNotificationsClient,
  executeNotificationAction,
  markAllNotificationsRead,
  markNotificationRead,
  clearAllUpdates,
  clearDoneList,
  silenceTopic,
  unsilenceTopic,
  restoreNotification,
  restoreNotifications,
  fetchTrustedSites,
  restoreClearedDialogs,
  forgetTrustedSite,
  clearableUpdateIds,
  inInboxTab,
  isFleetHandled,
  type InboxTab,
  type NotificationItem,
  type NotificationState,
  type SilenceTopic,
  type NotificationActionOpts,
} from '~/lib/notificationsApi'
import { toastUndo, toastAlert, toastNotice } from '~/lib/toast'
import { useCatchUp, useRefreshOn } from '~/lib/useRefreshOn'
import { t, tn } from '~/strings'
import { failureLine } from '~/lib/version'
import type { InboxViewProps } from '~/components/notifications/InboxView'
import { alsoWaitingOf, awayOf, needsOf } from '~/lib/inboxSections'
import type { UpdateFilter } from '~/components/notifications/updateKind'
import { globalSessionsApi } from '~/lib/sessionsApi'
import { clearedDialogs, inBatches, pileOf, staleRequests } from '~/lib/catchUp'
import { LATER_MS, readLater, splitLater, writeLater, type LaterMap } from '~/lib/inboxView'
import {
  SANDBOX_GRANTS_QUERY_KEY,
  SANDBOX_RULES_QUERY_KEY,
  SANDBOX_SUMMARY_QUERY_KEY,
  isSandboxGrantNotification,
} from '~/lib/sandboxGrantsApi'

/** A request that arrived, or one answered in a chat or on another device. */
const INBOX_EVENTS = ['inbox:change', 'notification:resolved', 'notification:restored'] as const

export interface InboxControllerOptions {
  /** Which list this is for: the first screen ('pending'), Updates ('all') or Done ('resolved'). */
  tab: InboxTab
  /** The item the address names, when the page has one open. A pane beside the chat has none. */
  linkedId?: string
  /** Closes the open item; only the page has one. */
  closeDetail?: () => void
  /** Sends a link inside HQ somewhere, for the detail's own links. */
  openLink?: (link: string) => void
  /** The page's own tab switch. */
  onTab?: (tab: InboxTab) => void
}

export interface InboxController {
  /** Everything InboxView draws. */
  view: InboxViewProps
  /** The rows of the open tab, after Later, the search and the old-requests filter. */
  items: NotificationItem[]
  loadData: () => Promise<void>
  handleAction: (id: string, action: string, opts?: NotificationActionOpts) => Promise<void>
  sendLater: (id: string) => void
  checkedAt: Date | null
}

/**
 * What the Inbox does behind its view: load the list for a tab, keep it current while it is open, and answer,
 * clear, restore and silence.
 */
export function useInbox({ tab, linkedId, closeDetail = () => undefined, openLink = () => undefined, onTab = () => undefined }: InboxControllerOptions): InboxController {
  const [filter, setFilter] = useState<UpdateFilter>('all')
  const [searchQuery, setSearchQuery] = useState('')
  const [loadingAction, setLoadingAction] = useState<string | null>(null)
  const [isRefreshing, setIsRefreshing] = useState(false)
  // When HQ last answered, and for which list: Done is a list of its own, and until it comes an empty page means nothing.
  const [checked, setChecked] = useState<{ at: Date; done: boolean } | null>(null)
  const checkedAt = checked && checked.done === (tab === 'resolved') ? checked.at : null
  const [loadFailed, setLoadFailed] = useState(false)
  // "Later" on an update keeps it out of the list for a few hours, in this browser only.
  const [later, setLater] = useState<LaterMap>(() => readLater())
  const [clock, setClock] = useState(() => Date.now())
  useEffect(() => {
    const id = window.setInterval(() => setClock(Date.now()), 60_000)
    return () => window.clearInterval(id)
  }, [])

  const notifications = useHQStore((s) => s.notifications)
  const setNotifications = useHQStore((s) => s.setNotifications)
  const unreadCount = useHQStore((s) => s.unreadNotificationsCount)
  const unreadUpdatesCount = useHQStore((s) => s.unreadUpdatesCount)
  const setNotificationCounts = useHQStore((s) => s.setNotificationCounts)
  const updateNotificationState = useHQStore((s) => s.updateNotificationState)
  const markRead = useHQStore((s) => s.markNotificationRead)

  // Reloads overlap (an event during a tab switch): only the newest answer is shown.
  const loadSeq = useRef(0)
  const loadData = useCallback(async () => {
    const seq = ++loadSeq.current
    setIsRefreshing(true)
    try {
      const done = tab === 'resolved'
      const res = await fetchNotificationsClient({ state: done ? 'resolved' : 'pending' })
      if (seq !== loadSeq.current) return
      setNotifications(res.notifications)
      // The Done list has nothing pending in it, so its counts would zero the badge.
      if (!done) setNotificationCounts(res.unread_count, res.pending_approvals_count, res.unread_updates_count, res.away_count)
      setChecked({ at: new Date(), done })
      setLoadFailed(false)
    } catch (e) {
      console.error('Failed to load notifications:', e)
      if (seq === loadSeq.current) setLoadFailed(true)
    } finally {
      setIsRefreshing(false)
    }
  }, [tab, setNotifications, setNotificationCounts])

  useEffect(() => {
    loadData()
  }, [loadData])

  // The list follows HQ while it is open: a request that arrives, or one answered in a chat or
  // on another device, shows here without Refresh. A reconnect and coming back to the tab read
  // again, since events sent meanwhile are gone.
  useCatchUp(loadData)
  useRefreshOn(INBOX_EVENTS, loadData)
  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState === 'visible') void loadData()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => document.removeEventListener('visibilitychange', onVisible)
  }, [loadData])

  // The address names the open item, so Back and a shared link both land on it.
  const selectedNotification = useMemo(() => notifications.find((n) => n.id === linkedId) ?? null, [linkedId, notifications])
  // Opening an item reads it.
  const openUnread = selectedNotification && selectedNotification.read === false && selectedNotification.state === 'pending' ? selectedNotification.id : null
  useEffect(() => {
    if (!openUnread) return
    markRead(openUnread)
    markNotificationRead(openUnread).catch(() => undefined)
  }, [openUnread, markRead])

  const queryClient = useQueryClient()

  const handleAction = async (id: string, action: string, opts?: NotificationActionOpts) => {
    setLoadingAction(`${action}-${id}`)
    try {
      const res = await executeNotificationAction(id, action, opts)
      if (res.success) {
        updateNotificationState(id, res.new_state as NotificationState)
        if (linkedId === id) closeDetail()
        const target = notifications.find((n) => n.id === id)
        if (target && isSandboxGrantNotification(target)) {
          void queryClient.invalidateQueries({ queryKey: SANDBOX_GRANTS_QUERY_KEY })
          void queryClient.invalidateQueries({ queryKey: SANDBOX_RULES_QUERY_KEY })
          void queryClient.invalidateQueries({ queryKey: SANDBOX_SUMMARY_QUERY_KEY })
        }
        if (action === 'dismiss' && target?.kind === 'value_item') {
          toastUndo(
            t('undo_update_cleared'),
            async () => {
              await restoreNotification(id)
              await loadData()
            },
            t('restored_updates'),
            'undo.inbox_cleared',
          )
        }
      }
    } finally {
      setLoadingAction(null)
    }
  }

  // The dialog answer route resolves the notice too; this mirrors that until the next load.
  const handleAnswered = (id: string, choice: 'approve' | 'decline') => {
    updateNotificationState(id, choice === 'approve' ? 'approved' : 'dismissed')
    if (linkedId === id) closeDetail()
  }

  // Only updates are cleared in bulk; a Needs-you request waits for its own answer.
  const handleClearUpdates = async () => {
    try {
      const ids = (await clearAllUpdates()).ids ?? clearableUpdateIds(notifications)
      await loadData()
      toastUndo(
        tn('updates_cleared', ids.length),
        async () => {
          await restoreNotifications(ids)
          await loadData()
        },
        t('restored_updates'),
        'undo.inbox_cleared',
      )
    } catch (err) {
      toastAlert(failureLine(err, 'fail_clear_updates_newer', t('fail_clear_updates_no_reply')))
    }
  }

  const failed = () => toastAlert(t('inbox_fail_no_reply'))
  const handleReadAll = () => markAllNotificationsRead().then(loadData).catch(failed)
  const handleClearDone = () =>
    clearDoneList()
      .then(loadData)
      .then(() => toastNotice(t('inbox_done_cleared')))
      .catch(failed)
  // Settings keeps its own copy of the silences; a change made here makes it read again.
  const forgetSilences = () => queryClient.invalidateQueries({ queryKey: ['inbox-silences'] })
  // Silencing is about what interrupts: the items stay listed. Undo turns the topic back on.
  const handleSilence = (topic: SilenceTopic) =>
    silenceTopic(topic)
      .then(loadData)
      .then(() => toastUndo(t('silence_done'), () => unsilenceTopic(topic).then(loadData).then(forgetSilences), t('silence_undone')))
      .then(forgetSilences)
      .catch(failed)

  const matching = useMemo(() => {
    // The first screen has no search box, so a search typed in the history does not narrow it.
    if (tab === 'pending') return needsOf(notifications)
    const q = searchQuery.trim().toLowerCase()
    // What needs the owner is on the first screen, so Updates does not list it a second time.
    return notifications.filter(
      (item) => inInboxTab(item, tab) && !(tab === 'all' && item.section === 'needs') && (!q || item.title.toLowerCase().includes(q) || item.description.toLowerCase().includes(q)),
    )
  }, [notifications, tab, searchQuery])
  const away = useMemo(() => awayOf(notifications), [notifications])
  const alsoWaiting = useMemo(() => alsoWaitingOf(notifications), [notifications])
  // Updates that wait for later leave the list; a request never does, since an approval has no Later.
  const { waiting, rest } = useMemo(
    () => (tab === 'all' ? splitLater(matching, later, clock) : { waiting: [], rest: matching }),
    [matching, later, clock, tab],
  )

  const sendLater = (id: string) => {
    const next = { ...later, [id]: Date.now() + LATER_MS }
    setLater(next)
    writeLater(next)
    if (linkedId === id) closeDetail()
    toastUndo(t('inbox_later_done'), async () => {
      const { [id]: _gone, ...back } = next
      setLater(back)
      writeLater(back)
    }, t('inbox_bring_back'))
  }
  const bringBack = (id: string) => {
    const { [id]: _gone, ...back } = later
    setLater(back)
    writeLater(back)
  }

  // The catch-up card sits under Also waiting: past five waiting helper requests, the ones whose helper is done can be cleared together.
  const helperSessions = useQuery({ queryKey: ['search', 'helpers'], queryFn: () => globalSessionsApi.list({}), enabled: tab === 'all', staleTime: 30_000, retry: false })
  const [clearing, setClearing] = useState(false)
  const waitingHelperRequests = useMemo(() => alsoWaiting.filter(isFleetHandled), [alsoWaiting])
  // Without an answer about the helpers nothing is called old, so nothing is offered for clearing by mistake.
  const stale = useMemo(() => (helperSessions.data ? staleRequests(waitingHelperRequests, helperSessions.data) : []), [waitingHelperRequests, helperSessions.data])
  const pile = tab === 'all' ? pileOf(waitingHelperRequests, stale) : null
  const items = rest
  const clearOld = async () => {
    setClearing(true)
    try {
      const cleared = await inBatches(stale, 6, (n) => executeNotificationAction(n.id, 'dismiss'))
      await loadData()
      if (cleared.length > 0) {
        const ids = cleared.map((n) => n.id)
        toastUndo(
          tn('inbox_pile_cleared', ids.length),
          async () => {
            await restoreClearedDialogs(ids)
            await loadData()
          },
          t('restored_updates'),
        )
      }
      if (cleared.length < stale.length) toastAlert(t('inbox_pile_failed'))
    } finally {
      setClearing(false)
    }
  }
  const restoreGone = (ids: string[]) =>
    restoreClearedDialogs(ids)
      .then(loadData)
      .then(() => toastNotice(tn('inbox_gone_restored', ids.length)))
      .catch(failed)

  const sites = useQuery({ queryKey: ['inbox-sites'], queryFn: fetchTrustedSites, enabled: tab === 'resolved', staleTime: 30_000 })
  const forgetSite = (site: string) =>
    forgetTrustedSite(site)
      .then(() => queryClient.invalidateQueries({ queryKey: ['inbox-sites'] }))
      .then(() => toastNotice(t('inbox_site_removed')))
      .catch(failed)

  // Updates counts what is unread, whichever tab is open.
  const updatesCount = tab === 'resolved' ? unreadUpdatesCount : notifications.filter((n) => inInboxTab(n, 'all') && n.section !== 'needs').length
  const canClearAll = tab === 'all' && unreadCount > 0 && clearableUpdateIds(notifications).length > 0

  const view: InboxViewProps = {
    tab,
    onTab,
    items,
    away,
    alsoWaiting,
    updatesCount,
    query: searchQuery,
    onQuery: setSearchQuery,
    filter,
    onFilter: setFilter,
    selected: selectedNotification,
    checkedAt,
    refreshing: isRefreshing,
    loadFailed,
    onRefresh: loadData,
    onClearAll: canClearAll ? handleClearUpdates : undefined,
    onReadAll: tab === 'all' && notifications.some((n) => inInboxTab(n, 'all') && n.read === false) ? handleReadAll : undefined,
    onClearDone: tab === 'resolved' && items.length > 0 ? handleClearDone : undefined,
    onSilence: handleSilence,
    later: waiting,
    pile,
    pileBusy: clearing,
    onClearOld: () => void clearOld(),
    cleared: tab === 'resolved' ? clearedDialogs(notifications) : undefined,
    onRestore: (ids) => void restoreGone(ids),
    onLater: sendLater,
    onBringBack: bringBack,
    sites: sites.data?.sites,
    onForgetSite: (site) => void forgetSite(site),
    onAction: handleAction,
    onClear: (id) => handleAction(id, 'dismiss').catch((e) => useHQStore.getState().setSystemNotice(answerErrorLine(e))),
    onAnswered: handleAnswered,
    loadingAction,
    onOpenLink: openLink,
  }
  return { view, items, loadData, handleAction, sendLater, checkedAt }
}
