import { peekOnClick } from '~/lib/peek'
import { type ReactNode, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { FileText, X } from 'lucide-react'
import { t } from '~/strings'
import { InboxView } from '~/components/notifications/InboxView'
import { useInbox } from '~/lib/useInbox'
import { isHtmlPath } from '~/lib/htmlDashboard'
import { downloadVaultFile } from '~/lib/vaultApi'
import { fetchTasksClient, type TaskItem } from '~/lib/tasksApi'
import { helperStatusLabel, type ChatHelperRun, type ChatHelperStatus } from '~/lib/subagentHelpers'
import { useHQStore } from '~/store/hqStore'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import type { InboxTab } from '~/lib/notificationsApi'
import type { PaneState, PaneTab } from '~/lib/workPane'

const TABS: { id: PaneTab; label: 'inbox_tab_needs' | 'chat_pane_activity' | 'chat_pane_tasks' | 'chat_pane_helpers' }[] = [
  { id: 'needs', label: 'inbox_tab_needs' },
  { id: 'activity', label: 'chat_pane_activity' },
  { id: 'tasks', label: 'chat_pane_tasks' },
  { id: 'helpers', label: 'chat_pane_helpers' },
]

interface Props {
  pane: PaneState
  onTab: (tab: PaneTab) => void
  onClose: () => void
  /** Sub-agent helpers asked in this chat. */
  chatHelpers?: ChatHelperRun[]
  /** The Helpers tab: the sessions this chat watches. */
  helpers: ReactNode
}

/** The pane beside a chat: what needs the person, what happened, the tasks in progress, and the helpers this chat watches. */
export function WorkPane({ pane, onTab, onClose, chatHelpers = [], helpers }: Props) {
  const needs = useHQStore((s) => s.pendingApprovalsCount)
  const unread = useHQStore((s) => s.unreadUpdatesCount)
  return (
    <>
      <div className="a-pane-head hq-pane-head">
        <div role="tablist" aria-label={t('chat_pane_tabs')} className="hq-pane-tabs">
          {TABS.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              id={`hq-pane-tab-${tab.id}`}
              aria-selected={pane.tab === tab.id}
              aria-controls="hq-pane-panel"
              tabIndex={pane.tab === tab.id ? 0 : -1}
              className="hq-pane-tab"
              onClick={(e) => {
                onTab(tab.id)
                // Four tabs do not always fit beside the close button; the one chosen is never left out of sight.
                e.currentTarget.scrollIntoView?.({ inline: 'nearest', block: 'nearest' })
              }}
              onKeyDown={(e) => {
                const at = TABS.findIndex((x) => x.id === pane.tab)
                const next = e.key === 'ArrowRight' ? at + 1 : e.key === 'ArrowLeft' ? at - 1 : null
                if (next === null) return
                e.preventDefault()
                const to = TABS[(next + TABS.length) % TABS.length].id
                onTab(to)
                requestAnimationFrame(() => document.getElementById(`hq-pane-tab-${to}`)?.focus())
              }}
            >
              {t(tab.label)}
              {/* Only Needs you carries a number; Activity has a quiet dot while something is unread, as the Inbox page does. */}
              {tab.id === 'needs' && needs > 0 && <em className="a-count">{needs}</em>}
              {tab.id === 'activity' && unread > 0 && <span className="a-dot hq-tab-dot" role="img" aria-label={t('inbox_updates_unread')} />}
            </button>
          ))}
        </div>
        <button type="button" className="a-ib sm" aria-label={t('close')} onClick={onClose}>
          <X className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      <div id="hq-pane-panel" role="tabpanel" aria-labelledby={`hq-pane-tab-${pane.tab}`} className="hq-pane-body">
        {pane.tab === 'needs' && <NeedsTab />}
        {pane.tab === 'activity' && <ActivityTab />}
        {pane.tab === 'tasks' && <TasksTab />}
        {pane.tab === 'helpers' && (
          <>
            {chatHelpers.length > 0 && <ChatHelpersSection helpers={chatHelpers} />}
            {helpers}
          </>
        )}
      </div>
    </>
  )
}

/** The requests waiting for the person, each with its own answer. The thread shows a stub for each while this is open. */
function NeedsTab() {
  const { view } = useInbox({ tab: 'pending' })
  return <InboxView {...view} embedded="needs" />
}

/** What happened while the person was away: Updates, and Done under the same switch. */
function ActivityTab() {
  const [tab, setTab] = useState<InboxTab>('all')
  const { view } = useInbox({ tab, onTab: setTab })
  return <InboxView {...view} embedded="activity" />
}

const STATUS_ORDER: Record<string, number> = { blocked: 0, ready_for_review: 1, in_progress: 2, to_do: 3 }
const STATUS_WORD = {
  blocked: 'tasks_blocked',
  ready_for_review: 'tasks_status_ready',
  in_progress: 'tasks_status_in_progress',
  to_do: 'tasks_status_to_do',
} as const

/** The tasks that are not done, those that need the person first. */
export function openTasks(tasks: TaskItem[]): TaskItem[] {
  return tasks
    .filter((x) => x.status !== 'complete' && !x.archived_at)
    .sort((a, b) => (STATUS_ORDER[a.status] ?? 9) - (STATUS_ORDER[b.status] ?? 9))
}

function TasksTab() {
  const tasks = useQuery({ queryKey: ['pane-tasks'], queryFn: async () => (await fetchTasksClient()).tasks, staleTime: 30_000, retry: false })
  const open = openTasks(tasks.data ?? [])
  return (
    <div className="hq-pane-tasks">
      {tasks.isPending && <p className="a-body-sm a-muted">{t('chat_pane_loading')}</p>}
      {!tasks.isPending && open.length === 0 && (
        <div className="hq-pane-empty">
          <p className="a-body-sm a-muted">{t('chat_pane_no_tasks')}</p>
        </div>
      )}
      {open.map((task) => (
        <Link key={task.id} to="/tasks" search={{ task: task.id }} className="a-li" onClick={peekOnClick({ kind: 'task', id: task.id })}>
          <span className="a-li-main">
            <b>{task.title}</b>
            <span>{t(STATUS_WORD[task.status as keyof typeof STATUS_WORD] ?? 'tasks_status_to_do')}</span>
          </span>
        </Link>
      ))}
      <Link to="/tasks" search={{}} className="a-btn quiet compact">
        {t('chat_pane_tasks_all')}
      </Link>
    </div>
  )
}

const HELPER_STATE_CLASS: Record<ChatHelperStatus, string> = {
  working: 'a-state working',
  done: 'a-state ready',
  needs_look: 'a-state needs',
  failed: 'a-state needs',
}

function canOpenInPane(path: string): boolean {
  return /\.md$/i.test(path) || isHtmlPath(path)
}

function HelperResultChip({ link }: { link: string }) {
  const fileName = link.split('/').filter(Boolean).pop() ?? link
  const label = t('chat_helper_open_result', { name: fileName })
  // A note opens in a Peek over the chat; a page or dashboard opens in the Vault.
  if (/\.md$/i.test(link)) {
    return (
      <button type="button" className="a-chip" aria-label={label} onClick={(e) => useVaultNoteStore.getState().openNote(link, e.currentTarget)}>
        <FileText className="a-ic xs" aria-hidden="true" />
        {fileName}
      </button>
    )
  }
  if (canOpenInPane(link)) {
    return (
      <Link to="/notes/$" params={{ _splat: link }} className="a-chip" aria-label={label}>
        <FileText className="a-ic xs" aria-hidden="true" />
        {fileName}
      </Link>
    )
  }
  return (
    <button type="button" className="a-chip" aria-label={label} onClick={() => void downloadVaultFile(link, fileName)}>
      <FileText className="a-ic xs" aria-hidden="true" />
      {fileName}
    </button>
  )
}

function ChatHelpersSection({ helpers }: { helpers: ChatHelperRun[] }) {
  return (
    <div className="hq-chat-side">
      <p className="a-grp">
        {t('chat_helpers_in_chat')} <em className="a-count">{helpers.length}</em>
      </p>
      <ul className="hq-ctx-list">
        {helpers.map((h) => {
          const detail = h.blocker ?? h.error
          return (
            <li key={h.id} className="hq-made hq-made-col">
              <div className="hq-made-row">
                <span className="hq-made-main">
                  <b>{h.name}</b>
                  {h.goal && <span className="a-body-sm a-muted">{h.goal}</span>}
                  {detail && <span className="a-cap a-muted">{detail}</span>}
                  {h.background && h.status === 'done' && !h.resultLink && (
                    <span className="a-cap a-muted">{t('chat_helper_background_note')}</span>
                  )}
                </span>
                <span className={HELPER_STATE_CLASS[h.status]}>{helperStatusLabel(h.status)}</span>
              </div>
              {h.resultLink && (
                <div className="a-chips">
                  <HelperResultChip link={h.resultLink} />
                </div>
              )}
            </li>
          )
        })}
      </ul>
    </div>
  )
}
