// The Update control at the foot of the sidebar, which is on screen whatever page covers the
// rest of the window. It shows only when there is something to say: an update downloading, one
// ready to install (one tap), or, once after an update, which build this is now.

export type Phase =
  | { phase: 'off'; reason: string }
  | { phase: 'idle' }
  | { phase: 'checking' }
  | { phase: 'downloading'; version: string }
  | { phase: 'ready'; version: string }
  | { phase: 'installing'; version: string }

export type Status = Phase & {
  build: string
  error: string | null
  checked_at: number | null
  updated: { from: string; to: string } | null
}

export type Tapped =
  | { outcome: 'helpers_working'; count: number }
  | { outcome: 'reopening'; version: string; failed: string[] }

export interface UpdateBackend {
  status(): Promise<Status>
  check(): Promise<void>
  seen(): Promise<void>
  apply(force: boolean): Promise<Tapped>
  onCheck(handler: () => void): Promise<unknown>
}

/** What the control shows. `action` is what a click does; none means it is only a line. */
export interface Pill {
  text: string
  title: string
  kind: 'ready' | 'busy' | 'note' | 'warn'
  action: 'apply' | 'apply_anyway' | 'seen' | 'none'
}

/** `0.9.1-main.1003` to `main.1003`. */
export function short(version: string): string {
  const m = /-main\.(\d+)$/.exec(version)
  return m ? `main.${m[1]}` : version
}

/** Local UI state the status alone does not carry. */
export interface Local {
  /** Set after a tap found helpers working: the next tap goes ahead. */
  helpers: number | null
  /** Set while a tap is being carried out, or the app is about to reopen. */
  tapping: boolean
  /** Set for a few seconds after Check for Updates found nothing. */
  upToDate: boolean
  /** Why the last tap failed. */
  tapError: string | null
}

export const fresh = (): Local => ({ helpers: null, tapping: false, upToDate: false, tapError: null })

export function pillFor(s: Status, local: Local): Pill | null {
  if (local.tapping) return { text: 'Updating…', title: 'Installing, then the app reopens', kind: 'busy', action: 'none' }
  if (s.phase === 'ready') {
    const v = short(s.version)
    if (local.helpers) {
      const who = local.helpers === 1 ? '1 helper is' : `${local.helpers} helpers are`
      return {
        text: `${who} working · Update anyway`,
        title: `Updating restarts the helper host; its helpers resume after. Your terminals keep running.`,
        kind: 'warn',
        action: 'apply_anyway',
      }
    }
    const err = local.tapError ?? s.error
    return {
      text: `Update to ${v}`,
      title: err ? `The last try failed: ${err}` : `Installs ${v} and the matching hq, then reopens. Your terminals keep running.`,
      kind: 'ready',
      action: 'apply',
    }
  }
  if (s.phase === 'installing') return { text: 'Updating…', title: '', kind: 'busy', action: 'none' }
  if (s.phase === 'downloading') return { text: `Downloading ${short(s.version)}…`, title: 'It installs only when you tap Update', kind: 'busy', action: 'none' }
  if (s.updated) return { text: `Updated to ${s.updated.to}`, title: `From ${s.updated.from}. Click to dismiss.`, kind: 'note', action: 'seen' }
  if (s.phase === 'checking') return { text: 'Checking for updates…', title: '', kind: 'busy', action: 'none' }
  if (local.upToDate) {
    if (s.phase === 'off') return { text: 'Updates are off', title: s.reason, kind: 'note', action: 'none' }
    if (s.error) return { text: 'Could not check', title: s.error, kind: 'warn', action: 'none' }
    return { text: `Up to date (${s.build})`, title: '', kind: 'note', action: 'none' }
  }
  return null
}

/** How often the control asks for the status, and how often right after Check for Updates. */
export const POLL_MS = 20_000
const FAST_MS = 1_000
const FAST_FOR_MS = 20_000
const UP_TO_DATE_MS = 6_000

/** Puts the control above the sidebar's foot and keeps it current. */
export function startUpdateControl(doc: Document, backend: UpdateBackend): void {
  const side = doc.getElementById('side')
  if (!side) return
  const el = doc.createElement('button')
  el.type = 'button'
  el.id = 'update'
  el.hidden = true
  side.insertBefore(el, doc.getElementById('side-foot'))

  let local = fresh()
  let last: Status | null = null
  let fastUntil = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  const paint = () => {
    const pill = last ? pillFor(last, local) : null
    el.hidden = !pill
    if (!pill) return
    el.textContent = pill.text
    el.title = pill.title
    el.className = `update-${pill.kind}`
    el.disabled = pill.action === 'none'
  }

  const refresh = async () => {
    clearTimeout(timer)
    try {
      last = await backend.status()
    } catch {
      // The app is closing or reopening; the next poll tries again.
    }
    if (fastUntil && Date.now() > fastUntil && last && last.phase !== 'checking' && last.phase !== 'downloading') {
      fastUntil = 0
      local.upToDate = last.phase !== 'ready'
      setTimeout(() => {
        local.upToDate = false
        paint()
      }, UP_TO_DATE_MS)
    }
    paint()
    timer = setTimeout(refresh, fastUntil ? FAST_MS : POLL_MS)
  }

  el.addEventListener('click', async () => {
    const pill = last ? pillFor(last, local) : null
    if (!pill) return
    if (pill.action === 'seen') {
      await backend.seen().catch(() => {})
      return refresh()
    }
    if (pill.action !== 'apply' && pill.action !== 'apply_anyway') return
    local.tapping = true
    local.tapError = null
    paint()
    try {
      const r = await backend.apply(pill.action === 'apply_anyway')
      if (r.outcome === 'helpers_working') {
        local.tapping = false
        local.helpers = r.count
        // The second ask stands for a short while, then the plain Update comes back.
        setTimeout(() => {
          local.helpers = null
          paint()
        }, 10_000)
      }
      // Reopening: stay on "Updating…" until the app quits.
    } catch (e) {
      local.tapping = false
      local.tapError = String(e)
    }
    paint()
  })

  backend.onCheck(() => {
    local.upToDate = false
    fastUntil = Date.now() + FAST_FOR_MS
    void backend.check().then(refresh)
  })
  doc.addEventListener('visibilitychange', () => {
    if (doc.visibilityState === 'visible') void refresh()
  })
  void refresh()
}
