// Which API reads the service worker keeps a copy of for offline use. Only GETs ever reach the worker's
// cache (the fetch handler returns early for any other method), so a note write, a suite edit or a block
// edit is never stored. Kept apart from sw.ts so a test can read it without a worker.
export const SW_CACHED_API: RegExp[] = [
  /^\/api\/notifications$/,
  /^\/api\/vault-asset$/,
  /^\/api\/search$/,
  /^\/api\/vault\/folders$/,
  /^\/api\/tasks\/[^/]+\/comments$/,
  /^\/api\/threads\/[^/]+\/messages$/,
  // A note and the suite's reads of it, so a sheet, deck or doc opens again with no connection.
  /^\/api\/note$/,
  /^\/api\/suite\/(sheet|plot|tile|blocks|media|preview)$/,
]

/** Pages the server draws itself, which the app's shell must never stand in for: the claude.ai connector's sign-in and its
 * metadata, and the browser coming back from GitHub or Google. The worker sees a redirect as an opaque, not-ok answer. */
const SERVER_PAGES = ['/oauth/', '/.well-known/', '/github/connect/', '/google/return']
export const isServerPage = (pathname: string): boolean => SERVER_PAGES.some((p) => pathname.startsWith(p))

export const isCachedApi = (pathname: string): boolean => SW_CACHED_API.some((re) => re.test(pathname))

/** What the worker posts to a page it answered with a saved shell from another build than HQ now serves. */
export const STALE_SHELL_MESSAGE = 'hq-stale-shell'

/** The build an HTML shell belongs to: the hashed files it loads. Two shells of one build list the same ones. */
export function shellBuild(html: string): string {
  return [...new Set(html.match(/\/assets\/[\w.-]+\.(?:js|css|woff2)/g) ?? [])].sort().join(' ')
}
