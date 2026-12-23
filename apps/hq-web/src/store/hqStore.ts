import { create } from 'zustand'
import { createJSONStorage, persist } from 'zustand/middleware'
import { idbStateStorage } from '~/lib/offlineCache'

import { compareTasksByActivity } from '~/components/tasks/hierarchy'
import { isFleetHandled } from '~/lib/notificationsApi'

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
  setNotificationCounts: (unread: number, pending: number, unreadUpdates?: number) => void
  /** Coding agents waiting on the person; drives the Workbench nav badge. Not persisted. */
  needsYouCount: number
  /** Helpers working right now, for the status line's "Connected · 2 working". Not persisted. */
  workingHelpersCount: number
  setNeedsYouCount: (count: number, working?: number) => void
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

      notifications: [],
      setNotifications: (notifications) => set({ notifications }),
      unreadNotificationsCount: 0,
      pendingApprovalsCount: 0,
      unreadUpdatesCount: 0,
      // An older HQ sends no unread-updates count: then the waiting items less the requests are the nearest answer.
      setNotificationCounts: (unreadNotificationsCount, pendingApprovalsCount, unreadUpdates) =>
        set({
          unreadNotificationsCount,
          pendingApprovalsCount,
          unreadUpdatesCount: unreadUpdates ?? Math.max(0, unreadNotificationsCount - pendingApprovalsCount),
        }),
      needsYouCount: 0,
      workingHelpersCount: 0,
      setNeedsYouCount: (needsYouCount, workingHelpersCount = 0) => set({ needsYouCount, workingHelpersCount }),
      workbenchFeedsCount: false,
      setWorkbenchFeedsCount: (workbenchFeedsCount) => set({ workbenchFeedsCount }),
      updateNotificationState: (id, state) =>
        set((s) => {
          const next = s.notifications.map((n) => (n.id === id ? { ...n, state } : n))
          const unread = next.filter((n) => n.state === 'pending').length
          const pending = next.filter(
            (n) => n.state === 'pending' && n.kind === 'action_needed' && !n.silenced && !isFleetHandled(n)
          ).length
          return { notifications: next, unreadNotificationsCount: unread, pendingApprovalsCount: pending }
        }),

      markNotificationRead: (id) => set((s) => ({ notifications: s.notifications.map((n) => (n.id === id ? { ...n, read: true } : n)) })),

      systemNotice: null,
      setSystemNotice: (systemNotice) => set({ systemNotice }),

      tasks: [],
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
      spaces: [],
      setSpaces: (spaces) => set({ spaces }),
      folders: [],
      setFolders: (folders) => set({ folders }),
      initiatives: [],
      setInitiatives: (initiatives) => set({ initiatives }),
    }), {
    name: 'hq-store',
    // Lists that paint instantly on the next visit, refreshed from the server behind them.
    storage: createJSONStorage(() => idbStateStorage),
    merge: (persistedState, currentState) => {
      const persisted = (persistedState as Partial<HQState>) || {}
      return {
        ...currentState,
        ...persisted,
        tasks: Array.isArray(persisted.tasks)
          ? [...persisted.tasks].sort(compareTasksByActivity)
          : currentState.tasks,
      }
    },
    partialize: (s) => ({
      tasks: s.tasks,
      spaces: s.spaces,
      folders: s.folders,
      initiatives: s.initiatives,
      notifications: s.notifications,
      unreadNotificationsCount: s.unreadNotificationsCount,
      pendingApprovalsCount: s.pendingApprovalsCount,
    }),
  }))
