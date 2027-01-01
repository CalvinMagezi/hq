import { Fragment } from 'react'
import { t, tn } from '~/strings'
import { Link, useRouterState } from '@tanstack/react-router'
import { BookOpen, CheckSquare, GitBranch, Inbox, ListTodo, Settings, Terminal } from 'lucide-react'
import { useHQStore } from '~/store/hqStore'
import { inboxBadge } from '~/lib/inboxBadge'
import { placesFor, useEdition } from '~/lib/edition'
import type { Place } from '~/lib/routes'
import { useHydrated } from '~/lib/useHydrated'
import { useWork } from '~/lib/workApi'

/**
 * One count for the Inbox badge: the requests waiting in the Inbox. A helper at a prompt is not
 * counted by itself: HQ answers it or, when it cannot, puts a request in the Inbox, and that
 * request is what counts. Counting both showed one question twice.
 */
export const inboxNeedsYou = (pending: number, _helpers = 0) => pending

const ICONS: Record<Exclude<Place['id'], 'chat'>, typeof BookOpen> = {
  notes: BookOpen,
  tasks: CheckSquare,
  work: ListTodo,
  topics: GitBranch,
  helpers: Terminal,
  inbox: Inbox,
}

const LABELS: Record<Place['id'], 'place_notes' | 'place_tasks' | 'place_chat' | 'place_work' | 'place_topics' | 'place_helpers' | 'place_inbox'> = {
  notes: 'place_notes',
  tasks: 'place_tasks',
  chat: 'place_chat',
  work: 'place_work',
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
/** Pages with no place of their own on the bar: each opens from Work (a row, a chip or the Settings Work group). */
const UNDER_WORK = ['topics', 'tasks', 'goals', 'reminders', 'helpers', 'screen', 'terminals', 'send']
export const underWork = (pathname: string) => UNDER_WORK.includes(pathname.split('/')[1] ?? '')

/** The places on the bar, as the rail (`a-rail-item`) or the phone's bottom bar (`a-nav-item`) draws them. Chat is raised on the HQ mark. */
export function PlaceLinks({ kind }: { kind: 'rail' | 'nav' }) {
  const helpers = useHQStore((s) => s.needsYouCount)
  const pending = useHQStore((s) => s.pendingApprovalsCount)
  const away = useHQStore((s) => s.awayCount)
  const count = inboxNeedsYou(pending, helpers)
  const badge = inboxBadge(count)
  const places = placesFor(useEdition())
  const running = useWork(false, places.some((p) => p.id === 'work')).data?.length ?? 0
  const pathname = useRouterState({ select: (r) => r.location.pathname })
  const drawnFor = useHydrated() ? 'page' : 'shell'
  const item = kind === 'rail' ? 'a-rail-item' : 'a-nav-item'
  return (
    // Drawn anew once hydrated: the shell's links have no lit place, and React keeps the attributes it was given.
    <Fragment key={drawnFor}>
      {places.map((place) => {
        const label = t(LABELS[place.id])
        const chat = place.id === 'chat'
        // Only the Inbox carries the count; a result not seen yet is a dot, never a number.
        const withBadge = place.id === 'inbox' && badge
        const news = place.id === 'inbox' && !badge && away > 0
        const atWork = place.id === 'work' && running > 0
        // Work stays lit on the pages opened from it, so the bar always says where you are.
        // The Graph is a picture of Notes and what hangs off them, so Notes stays lit on it.
        const within = (place.id === 'work' && underWork(pathname)) || (place.id === 'notes' && pathname === '/graph') ? ' is-on' : ''
        const Icon = place.id === 'chat' ? null : ICONS[place.id]
        return (
          // Not exact: the place stays lit on every address under it (/notes/Projects/Plan.md lights Notes).
          <Link
            key={place.id}
            to={place.path}
            search={{}}
            className={chat ? `${item} ${kind === 'rail' ? 'a-rail-chat' : 'a-nav-chat'}` : `${item}${within}`}
            aria-label={withBadge ? inboxAria(count) : news ? t('nav_inbox_away') : atWork ? tn('nav_work_running', running) : undefined}
            activeOptions={{ exact: false, includeSearch: false }}
          >
            {chat ? (
              <span className="a-hqb-wrap">
                <span className="a-hqb">
                  <span className="a-mark" />
                </span>
              </span>
            ) : (
              <span className="a-pill">
                {Icon && <Icon className="a-ic" aria-hidden="true" />}
                {withBadge && <span className="a-badge">{badge.label}</span>}
                {atWork && <span className="a-badge hq-atwork-count">{running > 9 ? '9+' : running}</span>}
                {news && <span className="hq-place-dot" aria-hidden="true" />}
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
  // Activity is a Settings row with an address of its own.
  const activity = useRouterState({ select: (r) => r.location.pathname === '/activity' })
  return (
    <Link key={drawnFor} to="/settings" search={{}} className={activity ? 'a-rail-item is-on' : 'a-rail-item'} activeOptions={{ exact: false, includeSearch: false }}>
      <span className="a-pill">
        <Settings className="a-ic" aria-hidden="true" />
      </span>
      {t('place_settings')}
    </Link>
  )
}
