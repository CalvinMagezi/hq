import { createRouter as createTanStackRouter } from '@tanstack/react-router'
import { routeTree } from './routeTree.gen'
import { adoptLinkToken, peekSignInArrival } from './lib/hqAuth'
import { lastKnownEdition } from './lib/edition'
import { currentHref } from './lib/routes'
import { installStaleBuildRecovery } from './lib/staleBuild'
import { RouteError } from './components/RouteError'
import { installFaultReports } from './lib/faults'
import { warmScreens } from './lib/warmScreens'

/**
 * The root route's `beforeLoad` sends an old address to its new home, but the page shell was built
 * for `/` and its root is already loaded, so on a first load that step never runs: `/tasks?task=x`
 * (the link HQ puts in a notification) stayed on the list and `/vault` stayed blank. Move the
 * address before the router reads it.
 */
function moveOldAddress(): void {
  const { pathname, search, hash } = window.location
  const href = currentHref({ pathname, search, hash }, { edition: lastKnownEdition(), signInLink: peekSignInArrival() })
  if (href) window.history.replaceState(null, '', href)
}

export function getRouter() {
  adoptLinkToken()
  if (typeof window !== 'undefined') moveOldAddress()
  if (typeof window !== 'undefined') installStaleBuildRecovery()
  installFaultReports()
  const router = createTanStackRouter({
    routeTree,
    scrollRestoration: true,
    defaultPreload: 'intent',
    defaultPreloadStaleTime: 30_000,
    defaultStaleTime: 30_000,
    // The default holds every first screen on its pending view for 500 ms after the shell hydrates, and no
    // route here has a pending view to show: Chat came up half a second after its data could have.
    defaultPendingMinMs: 0,
    defaultErrorComponent: RouteError,
  })
  if (typeof window !== 'undefined') warmScreens(router)
  return router
}

declare module '@tanstack/react-router' {
  interface Register {
    router: ReturnType<typeof getRouter>
  }
}
