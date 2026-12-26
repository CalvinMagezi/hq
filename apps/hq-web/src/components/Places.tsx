import { Fragment } from 'react'
import { t, tn } from '~/strings'
import { Link, useRouterState } from '@tanstack/react-router'
import { Bell, BookOpen, CheckSquare, GitBranch, Settings, Terminal } from 'lucide-react'
import { useHQStore } from '~/store/hqStore'
import { inboxBadge } from '~/lib/inboxBadge'
import { lastTopic } from '~/lib/lastTopic'
import { placesFor, useEdition } from '~/lib/edition'
import type { Place } from '~/lib/routes'
import { useHydrated } from '~/lib/useHydrated'

/**
 * One count for the Inbox badge: the requests waiting in the Inbox. A helper at a prompt is not
 * counted by itself: HQ answers it or, when it cannot, puts a request in the Inbox, and that
 * request is what counts. Counting both showed one question twice.
 */
export const inboxNeedsYou = (pending: number, _helpers = 0) => pending

const ICONS: Record<Exclude<Place['id'], 'chat'>, typeof BookOpen> = {
  notes: BookOpen,
  tasks: CheckSquare,
  topics: GitBranch,
  helpers: Terminal,
  inbox: Bell,
}

const LABELS: Record<Place['id'], 'place_notes' | 'place_tasks' | 'place_chat' | 'place_topics' | 'place_helpers' | 'place_inbox'> = {
  notes: 'place_notes',
  tasks: 'place_tasks',
  chat: 'place_chat',
  topics: 'place_topics',
  helpers: 'place_helpers',
  inbox: 'place_inbox',
}

/** The Inbox's spoken name with its count, the way the design reads it: "Inbox, 1 needs you". */
export function inboxAria(count: number): string {
  return count === 1 ? t('nav_inbox_needs_one') : t('nav_inbox_needs_many', { n: count })
}

/** Whether the address is inside the Vault. */
export const inVault = (pathname: string) => pathname === '/notes' || pathname.startsWith('/notes/')
const inTopics = (pathname: string) => pathname === '/topics' || pathname.startsWith('/topics/')

/** The places on the bar, as the rail (`a-rail-item`) or the phone's bottom bar (`a-nav-item`) draws them. Chat is raised on the HQ mark. */
export function PlaceLinks({ kind }: { kind: 'rail' | 'nav' }) {
  const helpers = useHQStore((s) => s.needsYouCount)
  const pending = useHQStore((s) => s.pendingApprovalsCount)
  const count = inboxNeedsYou(pending, helpers)
  const badge = inboxBadge(count)
  const topicsWorking = useHQStore((s) => s.topicsWorking)
  const topicsUnread = useHQStore((s) => s.topicsUnread)
  const places = placesFor(useEdition())
  const pathname = useRouterState({ select: (r) => r.location.pathname })
  const drawnFor = useHydrated() ? 'page' : 'shell'
  const item = kind === 'rail' ? 'a-rail-item' : 'a-nav-item'
  // Read on every change of address, which is when it can have changed.
  const left = inTopics(pathname) ? null : lastTopic()
  return (
    // Drawn anew once hydrated: the shell's links have no lit place, and React keeps the attributes it was given.
    <Fragment key={drawnFor}>
      {places.map((place) => {
        const label = t(LABELS[place.id])
        const chat = place.id === 'chat'
        // Inbox keeps its badge where it is a place (Lite). Chat shows the count only while the person is in the Vault or among the topics,
        // since in the chat the pill in its head says it.
        const withBadge = (place.id === 'inbox' || (place.id === 'chat' && (inVault(pathname) || inTopics(pathname)))) && badge
        // A new answer says more than work under way, so the count takes the dot's place.
        const answers = place.id === 'topics' && topicsUnread > 0
        const working = place.id === 'topics' && topicsWorking && !answers
        const Icon = place.id === 'chat' ? null : ICONS[place.id]
        return (
          // Not exact: the place stays lit on every address under it (/notes/Projects/Plan.md lights Notes).
          <Link
            key={place.id}
            // Coming to Topics from elsewhere reopens the topic left there; a tap while inside it goes to the list.
            {...(place.id === 'topics' && left ? { to: '/topics/$id' as const, params: { id: left } } : { to: place.path })}
            search={{}}
            className={chat ? `${item} ${kind === 'rail' ? 'a-rail-chat' : 'a-nav-chat'}` : item}
            aria-label={withBadge ? `${label}, ${place.id === 'chat' ? tn('chat_needs_pill', count) : inboxAria(count)}` : answers ? tn('topic_list_tab_unread', topicsUnread) : working ? t('topic_list_tab_working') : undefined}
            activeOptions={{ exact: false, includeSearch: false }}
          >
            {chat ? (
              <span className="a-hqb-wrap">
                <span className="a-hqb">
                  <span className="a-mark" />
                </span>
                {withBadge && badge && <span className="a-badge">{badge.label}</span>}
              </span>
            ) : (
              <span className="a-pill">
                {Icon && <Icon className="a-ic" aria-hidden="true" />}
                {withBadge && <span className="a-badge">{badge.label}</span>}
                {answers && <span className="a-badge hq-topics-count">{topicsUnread}</span>}
                {working && <span className="hq-place-dot" aria-hidden="true" />}
              </span>
            )}
            {label}
          </Link>
        )
      })}
    </Fragment>
  )
}

/** Settings at the foot of the rail; on a phone it is the gear in the top bar. */
export function SettingsRailLink() {
  const drawnFor = useHydrated() ? 'page' : 'shell'
  return (
    <Link key={drawnFor} to="/settings" search={{}} className="a-rail-item" activeOptions={{ exact: false, includeSearch: false }}>
      <span className="a-pill">
        <Settings className="a-ic" aria-hidden="true" />
      </span>
      {t('place_settings')}
    </Link>
  )
}
