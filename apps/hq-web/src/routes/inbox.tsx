import { createFileRoute, useNavigate, useParams, useRouter } from '@tanstack/react-router'
import { useState, useEffect, useCallback, useRef } from 'react'
import { restoreNotification, type InboxTab } from '~/lib/notificationsApi'
import { InboxView } from '~/components/notifications/InboxView'
import { neighbour, preferredItem } from '~/lib/inboxView'
import { useInbox } from '~/lib/useInbox'

export const Route = createFileRoute('/inbox')({
  validateSearch: (search: Record<string, unknown>): { tab?: 'updates' | 'done' } => {
    const tab = search.tab === 'updates' || search.tab === 'done' ? search.tab : undefined
    return tab ? { tab } : {}
  },
  component: NotificationsPage,
})

const TAB_OF_SEARCH: Record<'updates' | 'done', InboxTab> = { updates: 'all', done: 'resolved' }

/** The Inbox as a page: the lists from `useInbox`, an open item named by the address, keys, and a card that opens by itself on a wide screen. */
function NotificationsPage() {
  const { tab } = Route.useSearch()
  const linkedId = useParams({ strict: false }).id
  const navigate = useNavigate()
  const router = useRouter()
  const [activeTab, setActiveTab] = useState<InboxTab>(tab ? TAB_OF_SEARCH[tab] : 'pending')
  const closeDetail = useCallback(() => void navigate({ to: '/inbox' }), [navigate])
  const { view, items, loadData, handleAction, sendLater, checkedAt } = useInbox({
    tab: activeTab,
    linkedId,
    closeDetail,
    openLink: (link) => router.history.push(link),
    onTab: (next) => {
      setActiveTab(next)
      if (linkedId) closeDetail()
    },
  })
  const searchQuery = view.query

  // On a wide screen the card is never empty while something waits: the sign-in, or the oldest request, opens by itself.
  // Answering one closes it, and the next opens.
  const [wide, setWide] = useState(false)
  useEffect(() => {
    const query = window.matchMedia('(min-width: 1024px)')
    const update = () => setWide(query.matches)
    update()
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])
  const autoOpen = wide && activeTab === 'pending' && !linkedId && checkedAt !== null && searchQuery.trim() === '' ? preferredItem(items) : null
  useEffect(() => {
    if (autoOpen) void navigate({ to: '/inbox/$id', params: { id: autoOpen.id }, replace: true })
  }, [autoOpen, navigate])

  // Keys: J and K move, Esc goes back, E clears an update, H says Later, Z undoes the last clear.
  // An approval has no single-key answer on purpose; answering takes a deliberate click.
  const lastCleared = useRef<string | null>(null)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null
      if (e.ctrlKey || e.metaKey || e.altKey || (el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)))) return
      // With a sheet or a confirmation open, these keys are not about the list behind it.
      if (document.querySelector('dialog[open]')) return
      const open = items.find((n) => n.id === linkedId)
      const go = (step: 1 | -1) => {
        const id = neighbour(items, linkedId, step)
        if (id) void navigate({ to: '/inbox/$id', params: { id } })
      }
      if (e.key === 'j' || e.key === 'ArrowDown') go(1)
      else if (e.key === 'k' || e.key === 'ArrowUp') go(-1)
      else if (e.key === 'Escape' && linkedId) closeDetail()
      else if (e.key === 'e' && open && open.kind === 'value_item' && open.state === 'pending') {
        lastCleared.current = open.id
        void handleAction(open.id, 'dismiss')
      } else if (e.key === 'h' && open && open.kind === 'value_item' && open.state === 'pending') sendLater(open.id)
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
