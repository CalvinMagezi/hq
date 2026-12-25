// Web token for hq's /ws and /api when the server sets web_auth_token.
// A browser picks it up once from a `#token=` link (the fragment never reaches
// the server or its logs) and keeps it. With no token configured this is a no-op.
import { markSynced } from './offlineCache'
import { tokenStorage } from './sharedComputer'
import { HTTP_LOCKED, noteLocked, UNLOCK_HEADER, unlockToken } from './unlockToken'

const STORAGE_KEY = 'hq-web-token'
const LINK_PARAM = 'token'
const CODE_PARAM = 'code'

/** Take a token from the link once, then drop it from the address bar. */
function tokenFromLink(url: URL): string | null {
  const hash = new URLSearchParams(url.hash.replace(/^#/, ''))
  const fromHash = hash.get(LINK_PARAM)
  // Older links put it in the query; still read, but it has already been logged upstream.
  const fromQuery = url.searchParams.get(LINK_PARAM)
  const token = fromHash || fromQuery
  if (!token) return null
  url.searchParams.delete(LINK_PARAM)
  hash.delete(LINK_PARAM)
  url.hash = hash.toString()
  window.history.replaceState(null, '', url.toString())
  return token
}

function browserToken(): string | null {
  try {
    const fromLink = tokenFromLink(new URL(window.location.href))
    if (fromLink) {
      signInArrival = true
      tokenStorage()?.setItem(STORAGE_KEY, fromLink)
      return fromLink
    }
    return tokenStorage()?.getItem(STORAGE_KEY) ?? null
  } catch {
    return null
  }
}

function hqToken(): string | null {
  if (typeof window === 'undefined') return null
  return browserToken()
}

/** Owners paste whatever they were sent: the bare token or the whole login link. */
function tokenFromPaste(raw: string): string {
  const text = raw.trim()
  const marker = `${LINK_PARAM}=`
  const at = text.lastIndexOf(marker)
  if (at < 0) return text
  return text.slice(at + marker.length).split('&')[0].trim()
}

/** Take a one-time sign-in code from a `#code=` link (the QR code in Settings, Devices, or /login in a chat) and drop it from the address bar. */
function codeFromLink(url: URL): string | null {
  const hash = new URLSearchParams(url.hash.replace(/^#/, ''))
  const code = hash.get(CODE_PARAM)
  if (!code) return null
  hash.delete(CODE_PARAM)
  url.hash = hash.toString()
  window.history.replaceState(null, '', url.toString())
  return code
}

// A code from the link, held until the sign-in banner trades it.
let linkCode: string | null = null
// Set once a login link or a QR code brought this page, so the old address it carried opens Chat.
let signInArrival = false

/** The same answer without using it up, for the router's first look at the address. */
export function peekSignInArrival(): boolean {
  return signInArrival
}

/** Whether this page was opened by a login link or a one-time code; read once by the router. */
export function takeSignInArrival(): boolean {
  const was = signInArrival
  signInArrival = false
  return was
}

/**
 * Store the token from a `#token=` link, and hold the code from a `#code=` link, right away. The
 * index route redirects before any request runs, and the redirect drops the fragment, so waiting
 * for the first fetch to read it loses it.
 */
export function adoptLinkToken(): void {
  hqToken()
  if (typeof window === 'undefined') return
  try {
    const code = codeFromLink(new URL(window.location.href))
    if (code) signInArrival = true
    linkCode = code ?? linkCode
  } catch {
    // An unparseable address carries no code.
  }
}

/** The code a `#code=` link brought, once; the banner signs in with it. */
export function takeLinkCode(): string | null {
  const code = linkCode
  linkCode = null
  return code
}

/** Store a pasted token the way a `#token=` link does, replacing any older one. */
export function saveWebToken(raw: string): boolean {
  const token = tokenFromPaste(raw)
  if (!token) return false
  try {
    const store = tokenStorage()
    if (!store) return false
    store.setItem(STORAGE_KEY, token)
    return true
  } catch {
    return false
  }
}

// Set when the server itself answers 401: this browser has no token, or one that was rotated.
let signInNeeded = false
const signInListeners = new Set<() => void>()

function setSignInNeeded(next: boolean) {
  if (signInNeeded === next) return
  signInNeeded = next
  // The "you were signed out" reason belongs to one signed-out spell; a working sign-in ends it.
  if (!next) signedOut = false
  for (const listener of signInListeners) listener()
}

/** Whether the server refused this browser's token (or lack of one). */
export function needsSignIn(): boolean {
  return signInNeeded
}

/** Listen for changes to needsSignIn(); returns the unsubscribe. Fits useSyncExternalStore. */
export function onSignInChange(listener: () => void): () => void {
  signInListeners.add(listener)
  return () => signInListeners.delete(listener)
}

const HTTP_UNAUTHORIZED = 401
// The service worker marks the copies it answers from its cache with this header.
const FROM_CACHE_HEADER = 'x-hq-cache'

/**
 * Whether a 401 means HQ refused the sign-in this browser holds now. A copy from the worker's
 * cache says nothing, and neither does a request sent with an older token: it can finish after a
 * fresh sign-in, and wiping then would throw the new one away.
 */
export function refusedNow(res: Response, sentToken: string | null, currentToken: string | null): boolean {
  if (res.headers.has(FROM_CACHE_HEADER) || res.status !== HTTP_UNAUTHORIZED) return false
  return sentToken === currentToken
}

// Set when a refusal wiped a sign-in this browser held, so the prompt can say so.
let signedOut = false

/** Whether HQ refused a sign-in this browser held (it was signed out or its token rotated). */
export function wasSignedOut(): boolean {
  return signedOut
}

/** HQ refused this browser: wipe everything first, then ask to sign in. Once per signed-out spell,
 * so polling queries and other tabs cannot keep wiping (and echoing) while nobody is signed in. */
export function refuseSignIn() {
  if (signInNeeded) return
  dropRefusedToken()
  // Imported when needed: the wipe reaches the stores, which import this module.
  void import('./wipe').then((m) => m.wipeBrowser()).catch((err) => console.warn('wipe failed', err))
  setSignInNeeded(true)
}

/** Removes the refused token right away, before any await, so a token pasted a moment later stays. */
function dropRefusedToken() {
  try {
    const store = tokenStorage()
    if (!store || store.getItem(STORAGE_KEY) === null) return
    store.removeItem(STORAGE_KEY)
    signedOut = true
  } catch {
    // Blocked storage holds no token.
  }
}

/** Another tab of this HQ was refused and wiped this browser; this tab asks to sign in too. */
export function signedOutElsewhere(): boolean {
  if (signInNeeded) return false
  signedOut = true
  setSignInNeeded(true)
  return true
}

/** Track what a response says about sign-in and sync. A copy from the worker's cache says nothing about either, whatever its status. */
function noteAuth(res: Response, sentToken: string | null) {
  if (res.headers.has(FROM_CACHE_HEADER)) return
  if (res.status === HTTP_UNAUTHORIZED) {
    if (refusedNow(res, sentToken, hqToken())) refuseSignIn()
  } else if (res.ok) {
    setSignInNeeded(false)
    markSynced()
  }
}

/** Whether requests need the token, which means plain URLs will not load. */
export function hasWebToken(): boolean {
  return hqToken() !== null
}

/** Authorization header for clients that take headers but not a fetch, like pdf.js. */
export function authHeaders(): Record<string, string> {
  const token = hqToken()
  return token ? { Authorization: `Bearer ${token}` } : {}
}

/** Header the server requires on session-changing requests; a cross-site form or fetch cannot add it without a CORS preflight. */
export const CLIENT_HEADER = 'X-HQ-Client'
export const CLIENT_HEADER_VALUE = 'web'

const SAFE_METHODS = new Set(['GET', 'HEAD', 'OPTIONS'])

/** fetch() with the web token attached as a Bearer header when one is set. */
export async function hqFetch(input: string, init: RequestInit = {}): Promise<Response> {
  const token = hqToken()
  const headers = new Headers(init.headers)
  if (token) headers.set('Authorization', `Bearer ${token}`)
  const unlock = unlockToken()
  if (unlock) headers.set(UNLOCK_HEADER, unlock)
  if (!SAFE_METHODS.has((init.method ?? 'GET').toUpperCase())) headers.set(CLIENT_HEADER, CLIENT_HEADER_VALUE)
  const res = await fetch(input, { ...init, headers })
  noteAuth(res, token)
  if (res.status === HTTP_LOCKED) noteLocked()
  return res
}

const HTTP_NO_CONTENT = 204

/** A non-2xx API response, carrying the server's `error` message and the status. */
export class HqHttpError extends Error {
  constructor(message: string, readonly status: number) {
    super(message)
  }
}

const HTTP_UPGRADE_REQUIRED = 426
let upgradeHandler: (() => void) | null = null

/** Called when HQ refuses a call because this page is too old (426); version.ts sets it. */
export function setUpgradeHandler(handler: () => void) {
  upgradeHandler = handler
}

/** Parse an API response as JSON, throwing HqHttpError on a non-2xx status. */
export async function readJson<T>(res: Response): Promise<T> {
  if (!res.ok) {
    if (res.status === HTTP_UPGRADE_REQUIRED) upgradeHandler?.()
    const data = await res.json().catch(() => ({}))
    throw new HqHttpError(data.error || `${res.status} ${res.statusText}`, res.status)
  }
  if (res.status === HTTP_NO_CONTENT) return undefined as T
  return res.json()
}

/** JSON request helper: sends `body` as JSON when given. */
export async function hqJson<T>(url: string, method = 'GET', body?: unknown): Promise<T> {
  const init: RequestInit = { method }
  if (body !== undefined) {
    init.headers = { 'Content-Type': 'application/json' }
    init.body = JSON.stringify(body)
  }
  return readJson<T>(await hqFetch(url, init))
}

/**
 * URL for the chat socket. WebSockets cannot carry headers, so with a token set
 * the socket gets a single-use ticket that expires within seconds.
 */
export async function socketUrl(base: string): Promise<string> {
  if (!hasWebToken()) return base
  const { ticket } = await hqJson<{ ticket: string }>('/api/ws-ticket', 'POST')
  const sep = base.includes('?') ? '&' : '?'
  return `${base}${sep}ticket=${encodeURIComponent(ticket)}`
}
