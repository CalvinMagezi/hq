import { createFileRoute, useNavigate, useParams, useRouter } from '@tanstack/react-router'
import { useEffect, useCallback, useRef } from 'react'
import { restoreNotification, type InboxTab } from '~/lib/notificationsApi'
import { InboxView } from '~/components/notifications/InboxView'
import { neighbour } from '~/lib/inboxView'
import { useSeenOnLeave } from '~/lib/useSeenOnLeave'
import { useInbox } from '~/lib/useInbox'

export const Route = createFileRoute('/inbox')({
  validateSearch: (search: Record<string, unknown>): { tab?: 'updates' | 'done' } => {
    const tab = search.tab === 'updates' || search.tab === 'done' ? search.tab : undefined
    return tab ? { tab } : {}
  },
  component: NotificationsPage,
})

const TAB_OF_SEARCH: Record<'updates' | 'done', InboxTab> = { updates: 'all', done: 'resolved' }

const SEARCH_OF_TAB = (tab: InboxTab): { tab?: 'updates' | 'done' } => (tab === 'all' ? { tab: 'updates' } : tab === 'resolved' ? { tab: 'done' } : {})

/** The Inbox as a page: the lists from `useInbox`, the tab and an open item named by the address, and keys. */
function NotificationsPage() {
  const { tab } = Route.useSearch()
  const linkedId = useParams({ strict: false }).id
  const navigate = useNavigate()
  const router = useRouter()
  const activeTab: InboxTab = tab ? TAB_OF_SEARCH[tab] : 'pending'
  const closeDetail = useCallback(() => void navigate({ to: '/inbox', search: SEARCH_OF_TAB(activeTab) }), [navigate, activeTab])
  const { view, items, loadData, handleAction, sendLater } = useInbox({
    tab: activeTab,
    linkedId,
    closeDetail,
    openLink: (link) => router.history.push(link),
    onTab: (next) => void navigate({ to: '/inbox', search: SEARCH_OF_TAB(next) }),
  })
  // A result counts as seen once the owner leaves the first screen, so it is not said twice.
  const onHome = activeTab === 'pending'
  useSeenOnLeave(onHome, (view.away ?? []).map((n) => n.id))
  // What J and K move through: on the first screen, what needs the owner and then what happened.
  const keyed = onHome ? [...items, ...(view.away ?? [])] : items

  // Keys: J and K move, Esc goes back, E clears an update, H says Later, Z undoes the last clear.
  // An approval has no single-key answer on purpose; answering takes a deliberate click.
  const lastCleared = useRef<string | null>(null)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null
      if (e.ctrlKey || e.metaKey || e.altKey || (el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)))) return
      // With a sheet or a confirmation open, these keys are not about the list behind it.
      if (document.querySelector('dialog[open]')) return
      const open = keyed.find((n) => n.id === linkedId)
      const go = (step: 1 | -1) => {
        const id = neighbour(keyed, linkedId, step)
        if (id) void navigate({ to: '/inbox/$id', params: { id }, search: SEARCH_OF_TAB(activeTab) })
      }
      if (e.key === 'j' || e.key === 'ArrowDown') go(1)
      else if (e.key === 'k' || e.key === 'ArrowUp') go(-1)
      else if (e.key === 'Escape' && linkedId) closeDetail()
      else if (e.key === 'e' && open && open.kind === 'value_item' && open.state === 'pending') {
        lastCleared.current = open.id
        void handleAction(open.id, 'dismiss')
      } else if (e.key === 'h' && activeTab === 'all' && open && open.kind === 'value_item' && open.state === 'pending') sendLater(open.id)
      else if (e.key === 'z' && lastCleared.current) {
        const id = lastCleared.current
        lastCleared.current = null
        void restoreNotification(id).then(loadData)
      } else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })

  return <InboxView {...view} />
}
