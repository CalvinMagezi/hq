import type { AnyRouter } from '@tanstack/react-router'
import { whileWarming } from './staleBuild'

/** The screens a person moves between all day, most used first. Viewers and settings pages still load when opened. */
export const WARM_ROUTES = ['/chat', '/notes', '/notes/', '/notes/$', '/tasks', '/tasks/$id', '/inbox', '/inbox/$id', '/helpers', '/helpers/$id', '/reminders', '/settings', '/settings/'] as const
const SETTLE_MS = 5_000

interface Link {
  saveData?: boolean
  effectiveType?: string
}

/** Not on a data saver or a very slow link, where these bytes would be in the way of the ones being waited for. */
export const mayWarm = (link: Link | undefined): boolean => link?.saveData !== true && !/2g$/.test(link?.effectiveType ?? '')

/**
 * Fetches the everyday screens' code once the first page has settled (about 110 KB, once per build: the service worker
 * keeps it). Moving to a screen then never waits for its code, and still works while HQ is stopped or restarting.
 */
export function warmScreens(router: AnyRouter): void {
  const start = () => {
    if (!mayWarm((navigator as Navigator & { connection?: Link }).connection)) return
    void (async () => {
      for (const id of WARM_ROUTES) {
        const route = router.routesById[id]
        if (route) await whileWarming(async () => router.loadRouteChunk(route))
      }
    })()
  }
  setTimeout(() => ('requestIdleCallback' in window ? window.requestIdleCallback(start) : start()), SETTLE_MS)
}
