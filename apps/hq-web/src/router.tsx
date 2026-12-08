import { createRouter as createTanStackRouter } from '@tanstack/react-router'
import { routeTree } from './routeTree.gen'
import { adoptLinkToken } from './lib/hqAuth'
import { installStaleBuildRecovery } from './lib/staleBuild'
import { RouteError } from './components/RouteError'

export function getRouter() {
  adoptLinkToken()
  if (typeof window !== 'undefined') installStaleBuildRecovery()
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
  return router
}

declare module '@tanstack/react-router' {
  interface Register {
    router: ReturnType<typeof getRouter>
  }
}
