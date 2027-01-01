import {
  HeadContent,
  Link,
  Outlet,
  useNavigate,
  useRouterState,
  Scripts,
  createRootRoute,
  redirect,
} from '@tanstack/react-router'
import { PersistQueryClientProvider } from '@tanstack/react-query-persist-client'
import { CACHE_BUSTER, CACHE_MAX_AGE_MS, queryClient, queryPersister } from '~/lib/offlineCache'
import type { ReactNode } from 'react'
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { MoreHorizontal, Search, Settings } from 'lucide-react'
import { useHQStore } from '~/store/hqStore'
import { WebSocketProvider } from '~/context/WebSocketContext'
import { NoteChangedBridge } from '~/lib/useNoteChanged'
import { SearchOverlay } from '~/components/SearchOverlay'
import { QuickNoteOverlay } from '~/components/QuickNoteOverlay'
import { ScreenWatch } from '~/components/screen/ScreenWatch'
import { VaultNoteDrawer } from '~/components/VaultNoteDrawer'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import { InstallPrompt } from '~/components/InstallPrompt'
import { WhatsNewPopup } from '~/components/WhatsNew'
import { AppLockGate } from '~/components/AppLockGate'
import { openSignIn, SignedOutView, SignInPrompt } from '~/components/SignInPrompt'
import { isCover, needsSignInPage, ownsSignedOut } from '~/lib/covers'
import { titleWithWaiting } from '~/lib/inboxBadge'
import { inDesktopShell, titleWithDetail, useDetailTitle } from '~/lib/docTitle'
import { BalanceChip, HeaderTitle, placeFact, placeTitle } from '~/components/StatusLine'
import { UsageSheet } from '~/components/chat/UsageSheet'
import { HeaderClock } from '~/components/HeaderClock'
import { SavedStrip } from '~/components/SavedStrip'
import { ConnectionSheet } from '~/components/ConnectionSheet'
import { useConnection, type ConnectionState } from '~/lib/connection'
import { ToastHost } from '~/components/ui/Toast'
import { listenForDesktopDownloads } from '~/lib/desktopDownload'
import { AppRail } from '~/components/AppRail'
import { NeedsTray } from '~/components/notifications/NeedsTray'
import { PeekHost } from '~/components/peek/PeekHost'
import { BottomNav } from '~/components/BottomNav'
import { useTopicsNow } from '~/components/topics/useTopicsNow'
import { useNeedsYouCount } from '~/components/sessions/useNeedsYouCount'
import alignedCss from '~/styles/aligned-ui.css?url'
import appCss from '../../app.css?url'
// Tasks' shared utility classes ride in the main stylesheet. As the tasks route's own file, its link
// is in the head only on /tasks, which the shell (made once, for the home address) lacks: React
// reports the differing <link> as hydration error 418 and redraws the page.
import '~/components/tasks/leaf.css'
// The Screen and Work pages' styles, here for the same reason.
import '~/components/screen/screen.css'
import '~/components/screen/screen.desk.css'
import '~/components/screen/screen.phone.css'
import '~/components/work/work.css'
import '~/components/terminals/terminals.css'
import '~/components/graph/graph.css'
import { t } from '~/strings'
import { startDataCounter } from '~/lib/dataUsage'
import { useCatchUp, useRefreshOn } from '~/lib/useRefreshOn'
import { usePrintInLight } from '~/lib/printTheme'
import { visibleTimer } from '~/lib/visibleTimer'
import type { OpenRouterUsageResponse } from '~/lib/openrouterUsageApi'
import type { BudgetsResponse, ProvidersResponse } from '~/lib/usageApi'
import type { CopilotUsage } from '~/lib/copilotUsageApi'
import { headerChip } from '~/lib/headerChip'
import { fetchSettings, type HqSettings } from '~/lib/settingsApi'
import { hasWebToken, hqJson, needsSignIn, onSignInChange, refuseSignIn, signedOutElsewhere, takeSignInArrival, wasSignedOut } from '~/lib/hqAuth'
import { lastKnownEdition, setEdition, useEdition } from '~/lib/edition'
import { fetchHello } from '~/lib/hello'
import { listenForMenuReload, listenForStaleShell, noteHelloVersion, noteWaitingWorker } from '~/lib/version'
import { noteHqTimeZone } from '~/lib/time'
import { inNote, legacyRedirect, liteRedirect, routeTrail } from '~/lib/routes'
import { toastNotice } from '~/lib/toast'
import { isSharedComputer, watchIdle } from '~/lib/sharedComputer'
import { listenForWipe } from '~/lib/wipe'
import { syncPushSubscription } from '~/lib/webPush'
import { fetchSetupStatus, isSetupExempt, shouldRedirectToSetup, showsNoSignIn } from '~/lib/setupApi'
import { EMBED_HEAD_SCRIPT, readEmbedFlag } from '~/lib/embedHost'
import { EARLY_HELLO_SCRIPT } from '~/lib/earlyHello'
import { useMirrorWords, useOfferLeaveMirror } from '~/lib/mirror'
import { useThreadStore } from '~/store/threadStore'
import { TopBarSlotContext } from '~/lib/topBarSlot'
import { useHydrated } from '~/lib/useHydrated'
import { useQueryClient } from '@tanstack/react-query'
import { useKeyWords } from '~/lib/keyWords'
import { Menu } from '~/components/ui/Menu'
import { startGroupKeys } from '~/lib/groupKeys'


export function NotFoundPage() {
  return (
    <div role="status" className="flex flex-col items-start gap-3 p-6">
      <h1 className="a-h1">{t('not_found_title')}</h1>
      <p className="a-body">{t('not_found_body')}</p>
      <div className="flex gap-2">
        <button type="button" className="a-btn secondary" onClick={() => window.history.back()}>
          {t('not_found_back')}
        </button>
        <Link to="/chat" className="a-btn">
          {t('not_found_go_chat')}
        </Link>
      </div>
    </div>
  )
}

export const Route = createRootRoute({
  // Every old address (and `/`) goes to its new home before anything draws, keeping the item and the fragment.
  beforeLoad: ({ location }) => {
    const target = legacyRedirect(
      { pathname: location.pathname, search: location.searchStr ?? '', hash: location.hash ?? '' },
      { edition: lastKnownEdition(), signInLink: takeSignInArrival() },
    )
    if (target) throw redirect({ to: target.to as '/', search: target.search as never, hash: target.hash, replace: true })
  },
  head: () => ({
    scripts: [{ children: EMBED_HEAD_SCRIPT }, { children: EARLY_HELLO_SCRIPT }],
    meta: [
      { charSet: 'utf-8' },
      { name: 'viewport', content: 'width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content' },
      { title: t('doc_title') },
      { name: 'theme-color', content: '#000000' },
      // HQ's browser extension reads this and never presses or types on a page that has it.
      { name: 'agent-hq-app', content: 'owner' },
      { name: 'apple-mobile-web-app-capable', content: 'yes' },
      { name: 'apple-mobile-web-app-status-bar-style', content: 'black-translucent' },
    ],
    links: [
      // The design system's classes (a-*), before app.css so today's places keep their look.
      { rel: 'stylesheet', href: alignedCss },
      { rel: 'stylesheet', href: appCss },
      { rel: 'manifest', href: '/manifest.json' },
      { rel: 'icon', type: 'image/png', sizes: '32x32', href: '/icons/hq-favicon-32.png' },
      { rel: 'icon', type: 'image/png', sizes: '192x192', href: '/icons/hq-icon-192.png' },
      { rel: 'apple-touch-icon', sizes: '180x180', href: '/icons/hq-apple-touch-180.png' },
    ],
  }),
  component: RootComponent,
  notFoundComponent: NotFoundPage,
})

/** True inside the Android app's own screen (`?host=android`). The server render and the first client render say false, so hydration matches. */
/** How often an open app asks whether a new build was installed on the server. */
const SW_UPDATE_CHECK_MS = 30 * 60 * 1000

function useEmbedded(): boolean {
  return useSyncExternalStore(
    () => () => undefined,
    readEmbedFlag,
    () => false,
  )
}

function RootComponent() {
  const embedded = useEmbedded()
  return (
    <RootDocument>
      <WebSocketProvider>
        <NoteChangedBridge />
        <SetupRedirect />
        <CatchUpQueries />
        <VaultShell embedded={embedded} />
        <ScreenWatch />
      </WebSocketProvider>
    </RootDocument>
  )
}

/** When HQ comes back, what failed or went out of date while it was away is asked for again, so no page waits for a tap. */
function CatchUpQueries() {
  const client = useQueryClient()
  const before = useRef(false)
  useCatchUp(() => {
    // The first link of a page's life opens just after its first loads: only the ones that failed are asked again.
    const again = before.current
    before.current = true
    void client.refetchQueries({ type: 'active', predicate: (q) => q.state.status === 'error' || (again && q.isStale()) })
  })
  return null
}

function SetupRedirect() {
  // An effect, not useQuery, for the same prerender reason as CopilotChip. Checked once per load.
  const navigate = useNavigate()
  useEffect(() => {
    if (isSetupExempt(window.location.pathname)) return
    // The Android app has its own first-run screens; its host shows the page it asked for.
    if (readEmbedFlag()) return
    fetchSetupStatus()
      .then((status) => {
        // Replaces the page it left, so Back from setup does not return to a page that sends the visitor straight back.
        if (shouldRedirectToSetup(status) || showsNoSignIn(status)) void navigate({ to: '/setup', replace: true })
      })
      .catch(() => undefined)
  }, [navigate])
  return null
}

/** The balance or limit chip's words and its tone, or null when there is nothing to say. */
function useChip() {
  const client = useQueryClient()
  // A plain effect, not useQuery: a query hook in the root shell kept the build's prerender from
  // exiting, and effects never run there.
  const [data, setData] = useState<CopilotUsage | undefined>(undefined)
  const [openrouter, setOpenrouter] = useState<OpenRouterUsageResponse | undefined>(undefined)
  const [providers, setProviders] = useState<ProvidersResponse | undefined>(undefined)
  const [budgets, setBudgets] = useState<BudgetsResponse | undefined>(undefined)
  const [settings, setSettings] = useState<HqSettings | undefined>(undefined)
  const load = useCallback(() => {
    hqJson<CopilotUsage>('/api/copilot-usage')
      .then(setData)
      .catch(() => undefined)
    hqJson<OpenRouterUsageResponse>('/api/openrouter-usage')
      .then(setOpenrouter)
      .catch(() => undefined)
    hqJson<ProvidersResponse>('/api/usage/providers')
      .then(setProviders)
      .catch(() => undefined)
    hqJson<BudgetsResponse>('/api/budgets')
      .then(setBudgets)
      .catch(() => undefined)
    // Through the cache, so the chat head that wants the same answer a moment later does not ask again.
    client
      .fetchQuery({ queryKey: ['settings'], queryFn: fetchSettings, retry: false })
      .then(setSettings)
      .catch(() => undefined)
  }, [client])
  // No timer: HQ says when a limit or a key changed, and the chip catches up when the tab is shown.
  useEffect(() => {
    load()
    const onVisible = () => document.visibilityState === 'visible' && load()
    document.addEventListener('visibilitychange', onVisible)
    return () => document.removeEventListener('visibilitychange', onVisible)
  }, [load])
  useRefreshOn(['budget:change', 'settings:change'], load)
  return { ...headerChip({ budgets, copilot: data, openrouter, providers, settings }), to: '/settings/spending' as const }
}

/** The balance in the top bar. On Chat it opens the usage sheet over the conversation; elsewhere it opens Spending. */
function CopilotChip({ state, chip }: { state: ConnectionState; chip: ReturnType<typeof useChip> }) {
  const onChat = useRouterState({ select: (r) => r.location.pathname === '/' || r.location.pathname.startsWith('/chat') })
  const [open, setOpen] = useState(false)
  useEffect(() => {
    if (!onChat) setOpen(false)
  }, [onChat])
  if (state !== 'connected' || !chip.label) return null
  if (onChat) {
    return (
      <>
        <button type="button" className={`a-bal ${chip.limit ? 'warn' : ''}`} title={chip.title} aria-label={t('usage_head_open', { line: chip.label })} aria-haspopup="dialog" onClick={() => setOpen(true)}>
          <BalanceChip state={state} label={chip.label} title={chip.title} limit={chip.limit} bare />
        </button>
        {open && <UsageSheet onClose={() => setOpen(false)} />}
      </>
    )
  }
  return (
    <Link to={chip.to} className={`a-bal ${chip.limit ? 'warn' : ''}`} title={chip.title} aria-label={t('balance_aria', { balance: chip.label })}>
      <BalanceChip state={state} label={chip.label} title={chip.title} limit={chip.limit} bare />
    </Link>
  )
}

/** Search, the balance and Settings in one menu below 360 px (the design's `.a-top-more`). */
function MoreMenu({ state, chip, lite }: { state: ConnectionState; chip: ReturnType<typeof useChip>; lite: boolean }) {
  return (
    <div className="a-top-more">
      <Menu label={t('more_menu')} button={<MoreHorizontal className="a-ic" aria-hidden="true" />}>
        <button type="button" role="menuitem" className="a-menu-item" onClick={() => window.dispatchEvent(new Event('hq:open-search'))}>
          {t('more_search')}
        </button>
        {!lite && state === 'connected' && chip.label && (
          <Link to={chip.to} role="menuitem" className="a-menu-item">
            {t('more_spending', { balance: chip.label })}
          </Link>
        )}
        <Link to="/settings" role="menuitem" className="a-menu-item">
          {t('place_settings')}
        </Link>
      </Menu>
    </div>
  )
}

/** The search field from 1024 px, the search icon below it (the design's `.a-find`). */
function FindButton({ lite }: { lite: boolean }) {
  const keys = useKeyWords()
  const words = lite ? t('search_field_lite') : t('search_field_all')
  return (
    <button type="button" className="a-find" aria-label={words} onClick={() => window.dispatchEvent(new Event('hq:open-search'))}>
      <Search className="a-ic" aria-hidden="true" />
      <span>{words}</span>
      <kbd className="a-kbd" aria-hidden="true">{keys(t('search_kbd'))}</kbd>
    </button>
  )
}

const BUDGET_QUERY_KEYS = ['usage-budgets', 'usage-forecast', 'usage-providers', 'copilot-usage', 'openrouter-usage']
const refetchBudgetQueries = () => {
  for (const queryKey of BUDGET_QUERY_KEYS) void queryClient.invalidateQueries({ queryKey: [queryKey] })
}

const LITE_PLACE_NAMES = { chat: 'place_chat', work: 'place_work', topics: 'place_topics', helpers: 'place_helpers' } as const

function VaultShell({ embedded }: { embedded: boolean }) {
  useEffect(() => startDataCounter(), [])
  useEffect(() => startGroupKeys(), [])
  // The desktop app saves downloads itself and reports how each ended; say it once, at the root.
  useEffect(() => listenForDesktopDownloads(), [])
  useRefreshOn(['budget:change', 'settings:change'], refetchBudgetQueries)
  useNeedsYouCount()
  useTopicsNow()
  usePrintInLight()
  useOfferLeaveMirror()
  useMirrorWords(useThreadStore((s) => s.threads.find((x) => x.main)?.threadId))
  const signInNeeded = useSyncExternalStore(onSignInChange, needsSignIn, () => false)
  const pathname = useRouterState({ select: (r) => r.location.pathname })
  // The frame is drawn for the shell's address until the page has hydrated: its title, whether it is a
  // bare page and whether it has a bottom bar all follow the address (see useHydrated).
  const framePath = useHydrated() ? pathname : '/'
  // Where the person was, kept for the Vault: a page that mounts reads it during render, before this effect moves it on.
  useEffect(() => {
    routeTrail.current = pathname
  }, [pathname])
  const [sheetOpen, setSheetOpen] = useState(false)
  const [chatSlot, setChatSlot] = useState<HTMLDivElement | null>(null)
  const connection = useConnection()
  const chip = useChip()
  const edition = useEdition()
  const lite = edition === 'lite'
  const navigate = useNavigate()
  // Active is every task not yet done, the same count as Tasks' Active chip.
  const workingHelpers = useHQStore((s) => s.workingHelpersCount)
  const statusLineRef = useRef<HTMLButtonElement>(null)
  const cover = isCover(framePath)
  const signInPage = needsSignInPage({ signInNeeded, hadSignIn: hasWebToken() || wasSignedOut() })

  // A browser that never signed in opens the full page; once signed in, /signin returns to the start place.
  useEffect(() => {
    if (embedded) return
    if (signInPage && !ownsSignedOut(pathname)) void navigate({ to: '/signin', replace: true })
    else if (!signInNeeded && pathname === '/signin') void navigate({ to: lite ? '/notes' : '/chat', replace: true })
  }, [embedded, signInPage, signInNeeded, pathname, lite, navigate])

  // HQ says which edition it is; the rail and bar draw the places that edition serves.
  useEffect(() => {
    let alive = true
    const look = () =>
      void fetchHello().then((h) => {
        if (!alive || !h) return
        setEdition(h.edition)
        noteHelloVersion(h)
        noteHqTimeZone(h)
      })
    look()
    // An HQ that updated while the tab sat hidden is noticed the moment the tab is shown.
    const onVisible = () => document.visibilityState === 'visible' && look()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      alive = false
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [])

  // Lite has no Chat, Helpers or Spending: a stored link opens Notes (or This browser) with a line saying so.
  useEffect(() => {
    if (!lite) return
    const hit = liteRedirect(pathname)
    if (!hit) return
    void navigate({ to: hit.target.to as '/', replace: true })
    if (hit.notice?.key === 'lite_no_place') toastNotice(t('lite_no_place', { place: t(LITE_PLACE_NAMES[hit.notice.place]) }))
    if (hit.notice?.key === 'lite_no_spending') toastNotice(t('lite_no_spending'))
  }, [lite, pathname, navigate])

  // What waits for the person leads the title, so a browser tab (and the desktop app's Dock icon)
  // shows it without the page being open in front.
  const waiting = useHQStore((s) => s.pendingApprovalsCount)
  const openItem = useDetailTitle()
  useEffect(() => {
    const place = titleWithDetail(t('document_title', { place: placeTitle(pathname) }), openItem, inDesktopShell())
    document.title = titleWithWaiting(place, waiting)
  }, [pathname, waiting, openItem])

  // Another tab of this HQ was refused and wiped the browser: this one shows nothing either.
  useEffect(() => listenForWipe(signedOutElsewhere), [])
  // The desktop app's Reload ('hq:reload'): drafts first, then the newer build.
  useEffect(() => listenForMenuReload(window), [])
  // A shared computer signs out after 30 minutes with no input, wiping what this tab held.
  useEffect(() => (isSharedComputer() && !signInNeeded ? watchIdle(refuseSignIn) : undefined), [signInNeeded])

  // "Send to Chat" from anywhere: the text is already the draft, Chat opens with it.
  useEffect(() => {
    if (lite) return
    const open = () => void navigate({ to: '/chat' })
    window.addEventListener('hq:open-chat', open)
    return () => window.removeEventListener('hq:open-chat', open)
  }, [navigate, lite])

  // A file link in a chat or a note opens on the file's own page in HQ (PDF, picture, office file).
  useEffect(() => {
    const open = (e: Event) => {
      const path = (e as CustomEvent<string>).detail
      useVaultNoteStore.getState().closeNote()
      void navigate({ to: '/notes/$', params: { _splat: path } })
    }
    window.addEventListener('hq:open-file', open)
    return () => window.removeEventListener('hq:open-file', open)
  }, [navigate])

  useEffect(() => {
    if (typeof window === 'undefined' || !('serviceWorker' in navigator)) return

    // An installed app stays open for days and the browser looks for a new worker only on a
    // navigation, so it is asked again on a timer and whenever the app comes back into view.
    let registration: ServiceWorkerRegistration | undefined
    const checkForUpdate = () => void registration?.update().catch(() => undefined)
    const stopUpdateTimer = visibleTimer(checkForUpdate, SW_UPDATE_CHECK_MS)

    const stopStaleListener = listenForStaleShell(navigator.serviceWorker)
    navigator.serviceWorker
      .register('/sw.js')
      .then((reg) => {
        registration = reg
        if (reg.waiting) noteWaitingWorker(true)
        reg.addEventListener('updatefound', () => {
          const nextWorker = reg.installing
          if (!nextWorker) return
          nextWorker.addEventListener('statechange', () => {
            if (nextWorker.state === 'installed' && navigator.serviceWorker.controller) {
              noteWaitingWorker(true)
            }
          })
        })
      })
      .catch((err) => console.warn('[hq-sw] registration failed:', err))

    // A device that turned push on re-sends its subscription, so the server keeps it current.
    void syncPushSubscription()

    // Chunks this page loaded before the worker took control: hand them over for offline use.
    navigator.serviceWorker.ready.then((reg) => window.setTimeout(() => {
      const urls = performance
        .getEntriesByType('resource')
        .map((e) => new URL(e.name))
        .filter((u) => u.origin === location.origin && u.pathname.startsWith('/assets/'))
        .map((u) => u.pathname)
      reg.active?.postMessage({ type: 'CACHE_ASSETS', urls })
    }, ROUTE_CHUNKS_SETTLE_MS))
    return () => {
      stopUpdateTimer()
      stopStaleListener()
    }
  }, [])

  if (cover && !embedded) {
    return (
      <div className="a-app hq-root">
        <ToastHost />
        <SignInPrompt />
        <main className="a-main">
          <div className="hq-place">
            {signInNeeded && !ownsSignedOut(pathname) ? <SignedOutView pathname={pathname} embedded={false} /> : <Outlet />}
          </div>
        </main>
      </div>
    )
  }

  const signedOut = connection.state === 'signed_out'
  return (
    <div className="a-app hq-root">
      {!embedded && (
        <a className="a-skip" href="#hq-main">
          {t('skip_to_content')}
        </a>
      )}
      {!embedded && (
        <>
          <InstallPrompt />
          <SignInPrompt />
          {sheetOpen && <ConnectionSheet connection={connection} onClose={() => setSheetOpen(false)} />}
          <ToastHost />
          {/* After an update, once: what changed (docs/WHATS_NEW.md). */}
          {!signedOut && <WhatsNewPopup />}
          {/* The one Search, inside .a-app so it takes the design's widths. */}
          <SearchOverlay />
          {/* The app has its own quick note screen. Inside .a-app too: outside it the sheet stayed a phone's. */}
          <QuickNoteOverlay />
        </>
      )}
      {/* One sheet for every note link, whatever page it was clicked in; inside .a-app so it takes the design's widths. */}
      <VaultNoteDrawer />
      <div className="a-shell">
        {/* Signed out, only Sign in shows: no places, no gear (FirstRun 2). */}
        {!embedded && !signedOut && <AppRail />}
        {!embedded && (
          <header className="a-top" data-place={framePath.split('/')[1] || undefined}>
            <HeaderTitle
              title={placeTitle(framePath)}
              connection={connection}
              fact={placeFact(framePath, { workingHelpers })}
              onClick={() => setSheetOpen(true)}
              buttonRef={statusLineRef}
            />
            <div className="a-top-actions">
              {signedOut ? (
                <button type="button" className="a-btn compact" onClick={openSignIn}>
                  {t('signed_out_button')}
                </button>
              ) : (
                <>
                  <FindButton lite={lite} />
                  <HeaderClock />
                  {!lite && <CopilotChip state={connection.state} chip={chip} />}
                  <div ref={setChatSlot} className="hq-top-chat-actions" />
                  <Link to="/settings" className="a-ib a-top-gear" aria-label={t('place_settings')}>
                    <Settings className="a-ic" aria-hidden="true" />
                  </Link>
                  <MoreMenu state={connection.state} chip={chip} lite={lite} />
                </>
              )}
            </div>
          </header>
        )}
        {/* The Android app locks its own screen; the pages it shows inside it are never locked twice. */}
        {!embedded && !signedOut && !signInNeeded && <AppLockGate />}
        <main className="a-main" id="hq-main">
          {!embedded && !signedOut && !signInNeeded && <NeedsTray pathname={pathname} />}
          {!signedOut && !signInNeeded && <PeekHost />}
          {!embedded && <SavedStrip state={connection.state} pathname={pathname} />}
          <div className="hq-place">
            <TopBarSlotContext.Provider value={embedded || signedOut ? null : chatSlot}>
              {signInNeeded ? <SignedOutView pathname={pathname} embedded={embedded} /> : <Outlet />}
            </TopBarSlotContext.Provider>
          </div>
        </main>
        {!embedded && !signedOut && !inNote(framePath) && <BottomNav />}
      </div>
    </div>
  )
}

// Lets the first route's lazy chunks finish loading before they are reported to the worker.
const ROUTE_CHUNKS_SETTLE_MS = 3000

function RootDocument({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <head>
        <HeadContent />
      </head>
      <body>
        <PersistQueryClientProvider
          client={queryClient}
          persistOptions={{ persister: queryPersister, maxAge: CACHE_MAX_AGE_MS, buster: CACHE_BUSTER }}
        >
          {children}
          <Scripts />
        </PersistQueryClientProvider>
      </body>
    </html>
  )
}

