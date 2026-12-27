import { create } from 'zustand'
import { createJSONStorage, persist } from 'zustand/middleware'
import { idbStateStorage } from '~/lib/offlineCache'

import { compareTasksByActivity } from '~/components/tasks/hierarchy'
import { isUnseenResult } from '~/lib/inboxSections'

/** A list nothing has filled yet. The saved copy fills only these, so a list HQ already sent is told apart by reference. */
const NOT_LOADED: never[] = []

interface HQState {
  wsConnected: boolean
  /** The socket has been open at least once since this page loaded; not saved. */
  connectedOnce: boolean
  setWsConnected: (v: boolean) => void

  globalChatOpen: boolean
  setGlobalChatOpen: (v: boolean) => void
  chatUnreadCount: number
  bumpChatUnread: () => void
  clearChatUnread: () => void

  /** Text a note action hands the chat overlay to prefill its input. */
  chatDraft: string | null
  setChatDraft: (text: string | null) => void

  notifications: import('~/lib/notificationsApi').NotificationItem[]
  setNotifications: (items: import('~/lib/notificationsApi').NotificationItem[]) => void
  unreadNotificationsCount: number
  /** Waiting requests that need the person themselves; a helper's request its own session answers is not in it. */
  pendingApprovalsCount: number
  /** Updates not read yet: what the Activity tab counts. */
  unreadUpdatesCount: number
  /** Results not seen yet under While you were away: the dot on the Inbox, never a number. */
  awayCount: number
  setNotificationCounts: (unread: number, pending: number, unreadUpdates?: number, away?: number) => void
  /** HQ has sent the counts since the page opened. Not persisted. */
  countsLoaded: boolean
  /** Coding agents waiting on the person; drives the Workbench nav badge. Not persisted. */
  needsYouCount: number
  /** Helpers working right now, for the status line's "Connected · 2 working". Not persisted. */
  workingHelpersCount: number
  setNeedsYouCount: (count: number, working?: number) => void
  /** HQ is at work in a topic (a reply or a helper): the dot on the Topics place. */
  topicsWorking: boolean
  /** Topics with an answer the owner has not seen. */
  topicsUnread: number
  setTopicsNow: (working: boolean, unread: number) => void
  /** True while the Workbench list (unfiltered) is open and feeds the count itself, so the nav need not poll. */
  workbenchFeedsCount: boolean
  setWorkbenchFeedsCount: (feeds: boolean) => void
  updateNotificationState: (id: string, state: import('~/lib/notificationsApi').NotificationState) => void
  markNotificationRead: (id: string) => void

  systemNotice: string | null
  setSystemNotice: (message: string | null) => void

  tasks: import('~/lib/tasksApi').TaskItem[]
  setTasks: (tasks: import('~/lib/tasksApi').TaskItem[]) => void
  upsertTask: (task: import('~/lib/tasksApi').TaskItem) => void
  removeTask: (id: string) => void
  selectedTaskId: string | null
  setSelectedTaskId: (id: string | null) => void
  spaces: import('~/lib/tasksApi').Space[]
  setSpaces: (spaces: import('~/lib/tasksApi').Space[]) => void
  folders: import('~/lib/tasksApi').Folder[]
  setFolders: (folders: import('~/lib/tasksApi').Folder[]) => void
  initiatives: import('~/lib/tasksApi').Initiative[]
  setInitiatives: (initiatives: import('~/lib/tasksApi').Initiative[]) => void
}

/**
 * Lays the copy saved on this device under what the page already has. The read is async, so HQ's own answer can land
 * first; the saved copy must never replace it, or the Inbox says "all caught up" over waiting requests.
 */
export function mergeSaved(persistedState: unknown, current: HQState): HQState {
  const saved = (persistedState ?? {}) as Partial<HQState>
  const list = <T,>(now: T[], before: T[] | undefined): T[] => (now === NOT_LOADED && Array.isArray(before) ? before : now)
  const tasks = list(current.tasks, saved.tasks)
  return {
    ...current,
    tasks: tasks === current.tasks ? tasks : [...tasks].sort(compareTasksByActivity),
    spaces: list(current.spaces, saved.spaces),
    folders: list(current.folders, saved.folders),
    initiatives: list(current.initiatives, saved.initiatives),
    notifications: list(current.notifications, saved.notifications),
    ...(current.countsLoaded
      ? {}
      : {
          unreadNotificationsCount: saved.unreadNotificationsCount ?? current.unreadNotificationsCount,
          pendingApprovalsCount: saved.pendingApprovalsCount ?? current.pendingApprovalsCount,
          awayCount: saved.awayCount ?? current.awayCount,
        }),
  }
}

export const useHQStore = create<HQState>()(
  persist(
    (set) => ({
      wsConnected: false,
      connectedOnce: false,
      setWsConnected: (wsConnected) => set((s) => ({ wsConnected, connectedOnce: s.connectedOnce || wsConnected })),

      globalChatOpen: false,
      setGlobalChatOpen: (v) => set({ globalChatOpen: v }),
      chatUnreadCount: 0,
      bumpChatUnread: () => set((s) => ({ chatUnreadCount: s.chatUnreadCount + 1 })),
      clearChatUnread: () => set({ chatUnreadCount: 0 }),

      chatDraft: null,
      setChatDraft: (chatDraft) => set({ chatDraft }),

      notifications: NOT_LOADED,
      setNotifications: (notifications) => set({ notifications }),
      unreadNotificationsCount: 0,
      pendingApprovalsCount: 0,
      unreadUpdatesCount: 0,
      awayCount: 0,
      countsLoaded: false,
      // An older HQ sends no unread-updates count: then the waiting items less the requests are the nearest answer.
      setNotificationCounts: (unreadNotificationsCount, pendingApprovalsCount, unreadUpdates, away) =>
        set((s) => ({
          awayCount: away ?? s.awayCount,
          countsLoaded: true,
          unreadNotificationsCount,
          pendingApprovalsCount,
          unreadUpdatesCount: unreadUpdates ?? Math.max(0, unreadNotificationsCount - pendingApprovalsCount),
        })),
      needsYouCount: 0,
      topicsWorking: false,
      topicsUnread: 0,
      setTopicsNow: (topicsWorking, topicsUnread) => set({ topicsWorking, topicsUnread }),
      workingHelpersCount: 0,
      setNeedsYouCount: (needsYouCount, workingHelpersCount = 0) => set({ needsYouCount, workingHelpersCount }),
      workbenchFeedsCount: false,
      setWorkbenchFeedsCount: (workbenchFeedsCount) => set({ workbenchFeedsCount }),
      updateNotificationState: (id, state) =>
        set((s) => {
          const next = s.notifications.map((n) => (n.id === id ? { ...n, state } : n))
          const unread = next.filter((n) => n.state === 'pending').length
          const pending = next.filter((n) => n.state === 'pending' && n.section === 'needs').length
          const gone = state !== 'pending' && s.notifications.some((n) => n.id === id && isUnseenResult(n))
          return { notifications: next, unreadNotificationsCount: unread, pendingApprovalsCount: pending, awayCount: Math.max(0, s.awayCount - (gone ? 1 : 0)) }
        }),

      markNotificationRead: (id) =>
        set((s) => ({
          notifications: s.notifications.map((n) => (n.id === id ? { ...n, read: true } : n)),
          awayCount: Math.max(0, s.awayCount - (s.notifications.some((n) => n.id === id && isUnseenResult(n)) ? 1 : 0)),
        })),

      systemNotice: null,
      setSystemNotice: (systemNotice) => set({ systemNotice }),

      tasks: NOT_LOADED,
      setTasks: (tasks) => set({ tasks: [...tasks].sort(compareTasksByActivity) }),
      upsertTask: (task) =>
        set((s) => {
          const exists = s.tasks.some((t) => t.id === task.id)
          const tasks = exists ? s.tasks.map((t) => (t.id === task.id ? task : t)) : [task, ...s.tasks]
          return { tasks: tasks.sort(compareTasksByActivity) }
        }),
      removeTask: (id) => set((s) => ({ tasks: s.tasks.filter((t) => t.id !== id) })),
      selectedTaskId: null,
      setSelectedTaskId: (id) => set({ selectedTaskId: id }),
      spaces: NOT_LOADED,
      setSpaces: (spaces) => set({ spaces }),
      folders: NOT_LOADED,
      setFolders: (folders) => set({ folders }),
      initiatives: NOT_LOADED,
      setInitiatives: (initiatives) => set({ initiatives }),
    }), {
    name: 'hq-store',
    // Lists that paint instantly on the next visit, refreshed from the server behind them.
    storage: createJSONStorage(() => idbStateStorage),
    merge: mergeSaved,
    partialize: (s) => ({
      tasks: s.tasks,
      spaces: s.spaces,
      folders: s.folders,
      initiatives: s.initiatives,
      notifications: s.notifications,
      unreadNotificationsCount: s.unreadNotificationsCount,
      pendingApprovalsCount: s.pendingApprovalsCount,
      awayCount: s.awayCount,
    }),
  }))
