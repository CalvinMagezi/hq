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
  updated: { from: string; to: string; changed?: string[]; failed?: string[] } | null
  /** The owner chose to install once no desk or helper is working. */
  when_idle?: boolean
}

export interface VersionLine {
  what: string
  build: string
  mark: 'same' | 'behind' | 'waiting' | 'unknown'
  note: string
  /** A button for this line (`restart_terminal_host`). */
  action?: string | null
  /** How many terminals restarting this host would end. */
  open?: number | null
}

export interface Versions {
  app: string
  lines: VersionLine[]
  in_step: boolean
  /** Lines that need something done. */
  behind?: number
  /** Lines that wait on purpose and catch up by themselves. */
  waiting?: number
}

export type Tapped =
  | { outcome: 'helpers_working'; count: number }
  | { outcome: 'waiting'; count: number }
  | { outcome: 'reopening'; version: string; failed: string[] }

export interface UpdateBackend {
  status(): Promise<Status>
  check(): Promise<void>
  seen(): Promise<void>
  apply(force: boolean, whenIdle?: boolean): Promise<Tapped>
  /** Stops waiting to install once desks are idle. */
  cancelIdle(): Promise<void>
  versions(): Promise<Versions>
  /** Ends the terminal host (the window has asked first); resolves to how many terminals it held. */
  restartHost(): Promise<Moved>
  /** Puts the words on the clipboard; false when the window would not let it. */
  copy(text: string): Promise<boolean>
  openChat(): Promise<void>
  onCheck(handler: () => void): Promise<unknown>
  onVersions(handler: () => void): Promise<unknown>
}

/** What the control shows. `action` is what a click does; none means it is only a line. */
export interface Pill {
  text: string
  title: string
  kind: 'ready' | 'busy' | 'note' | 'warn'
  action: 'apply' | 'apply_anyway' | 'when_idle' | 'cancel_idle' | 'seen' | 'versions' | 'none'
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
  /** The last list of what each piece runs, once asked for. */
  versions: Versions | null
}

export const fresh = (): Local => ({ helpers: null, tapping: false, upToDate: false, tapError: null, versions: null })

/** How many pieces need something done (not the ones that catch up by themselves). */
/** What moving the terminal host did (`terminals::handover::Moved`). */
export interface Moved {
  ended: number
  restored: number
  resumed: string[]
  failed: string[]
}

/** The line shown after the terminal host moved, in plain words. */
export function movedText(m: Moved): string {
  const parts = [m.restored === 1 ? '1 terminal is back' : `${m.restored} terminals are back`]
  if (m.resumed.length) parts.push(m.resumed.length === 1 ? '1 agent resumed where it left off' : `${m.resumed.length} agents resumed where they left off`)
  const text = `${parts.join(', ')}.`
  return m.failed.length ? `${text} Not resumed: ${m.failed.join('; ')}` : text
}

export function behind(v: Versions | null): number {
  return v ? v.lines.filter((l) => l.mark === 'behind').length : 0
}

/** The pieces that run an older build on purpose until a terminal closes or a tool restarts. */
export function waitingOn(v: Versions | null): VersionLine[] {
  return v ? v.lines.filter((l) => l.mark === 'waiting') : []
}

/** What the sidebar adds after "Updated to ...", in plain words. */
function after(v: Versions | null): string {
  const n = behind(v)
  if (n) return ` · ${n} to fix`
  const w = waitingOn(v)
  if (w.length === 1) return ` · ${w[0].what.toLowerCase()} catches up later`
  if (w.length > 1) return ` · ${w.length} pieces catch up later`
  return ''
}

/** The question for HQ's chat: what is behind, what is open, what was already told. */
export function askText(v: Versions): string {
  const rows = v.lines.map((l) => `- ${l.what}: ${l.build}${l.mark === 'same' ? '' : ` (${l.mark})`}${l.note ? `. ${l.note}` : ''}`)
  return [
    `The desktop app updated to ${v.app}, and not everything on this Mac is on it:`,
    ...rows,
    '',
    'Look at what the helpers are running and tell me whether I can bring the rest onto the new build without losing work.',
    'If a restart would end terminals, say which ones and what is in them first. Do not restart anything without asking me.',
  ].join('\n')
}

export function pillFor(s: Status, local: Local): Pill | null {
  if (local.tapping) return { text: 'Updating…', title: 'Installing, then the app reopens', kind: 'busy', action: 'none' }
  if (s.phase === 'ready') {
    const v = short(s.version)
    if (s.when_idle) {
      return { text: `${v} installs when every session finishes`, title: 'Click to stop waiting', kind: 'note', action: 'cancel_idle' }
    }
    if (local.helpers) {
      const who = local.helpers === 1 ? '1 session is' : `${local.helpers} sessions are`
      return {
        text: `${who} working · Install when they finish`,
        title: `Waits until nothing is working, then installs and reopens. Update now restarts the helper host and the terminal host instead; every agent resumes where it left off.`,
        kind: 'warn',
        action: 'when_idle',
      }
    }
    const err = local.tapError ?? s.error
    return {
      text: `Update to ${v}`,
      title: err ? `The last try failed: ${err}` : `Installs ${v} and the matching hq, then reopens. Your terminals come back and each agent resumes where it left off.`,
      kind: 'ready',
      action: 'apply',
    }
  }
  if (s.phase === 'installing') return { text: 'Updating…', title: '', kind: 'busy', action: 'none' }
  if (s.phase === 'downloading') return { text: `Downloading ${short(s.version)}…`, title: 'It installs only when you tap Update', kind: 'busy', action: 'none' }
  if (s.updated) {
    const n = behind(local.versions)
    const did = [...(s.updated.changed ?? []), ...(s.updated.failed ?? []).map((f) => `Could not: ${f}`)]
    return {
      text: `Updated to ${s.updated.to}${after(local.versions)}`,
      title: [`From ${s.updated.from}.`, ...did, 'Click to dismiss.'].join('\n'),
      kind: n || s.updated.failed?.length ? 'warn' : 'note',
      action: 'seen',
    }
  }
  if (s.phase === 'checking') return { text: 'Checking for updates…', title: '', kind: 'busy', action: 'none' }
  if (local.upToDate) {
    if (s.phase === 'off') return { text: 'Updates are off', title: s.reason, kind: 'note', action: 'none' }
    if (s.error) return { text: 'Could not check', title: s.error, kind: 'warn', action: 'none' }
    return { text: `Up to date (${s.build})`, title: 'Click to see what each piece on this Mac runs', kind: 'note', action: 'versions' }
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
  // While sessions are working the pill offers to wait; this is the way to go ahead now instead.
  const now = doc.createElement('button')
  now.type = 'button'
  now.id = 'update-now'
  now.className = 'update-note'
  now.textContent = 'Update now'
  now.hidden = true
  side.insertBefore(now, doc.getElementById('side-foot'))
  const panel = doc.createElement('div')
  panel.id = 'update-versions'
  panel.hidden = true
  side.insertBefore(panel, el)
  let showing = false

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
    now.hidden = pill.action !== 'when_idle'
  }

  const paintVersions = () => {
    panel.hidden = !showing || !local.versions
    if (panel.hidden || !local.versions) return
    const v = local.versions
    panel.replaceChildren()
    const head = doc.createElement('button')
    head.type = 'button'
    head.className = 'uv-head'
    head.textContent = v.in_step
      ? `Versions on this Mac · all ${v.app}`
      : v.behind
        ? 'Versions on this Mac · some need fixing'
        : 'Versions on this Mac · nothing to do'
    head.title = 'Click to close'
    head.addEventListener('click', () => {
      showing = false
      paintVersions()
    })
    panel.append(head)
    for (const l of v.lines) {
      const row = doc.createElement('div')
      row.className = `uv-row uv-${l.mark}`
      const name = doc.createElement('span')
      name.textContent = l.what
      const build = doc.createElement('span')
      build.className = 'uv-build'
      build.textContent = l.build
      row.append(name, build)
      panel.append(row)
      if (l.note) {
        const note = doc.createElement('div')
        note.className = 'uv-note'
        note.textContent = l.note
        panel.append(note)
      }
      if (l.action === 'restart_terminal_host' && l.mark !== 'same') panel.append(restartButton(l))
    }
    if (!v.in_step) panel.append(askButton(v))
    if (message) {
      const m = doc.createElement('div')
      m.className = 'uv-note'
      m.textContent = message
      panel.append(m)
    }
  }

  let armed = false
  let armTimer: ReturnType<typeof setTimeout> | undefined
  let message = ''

  const restartButton = (l: VersionLine) => {
    const b = doc.createElement('button')
    b.type = 'button'
    b.className = 'uv-act'
    const n = l.open ?? 0
    const ends = n === 1 ? 'the 1 open terminal' : `the ${n} open terminals`
    b.textContent = armed ? `Move it now? Click again` : `Move it now (${ends} come back)`
    b.title = 'Your spaces and tabs come back, and each agent that was running is resumed with its own resume command. A turn in the middle of an answer is cut short.'
    b.addEventListener('click', async () => {
      if (!armed) {
        armed = true
        clearTimeout(armTimer)
        armTimer = setTimeout(() => {
          armed = false
          paintVersions()
        }, 8_000)
        return paintVersions()
      }
      armed = false
      clearTimeout(armTimer)
      message = 'Moving the terminal host to the new build…'
      paintVersions()
      try {
        message = movedText(await backend.restartHost())
      } catch (e) {
        message = `Could not move it: ${String(e)}. Nothing was lost; your terminals are still where they were.`
      }
      void loadVersions()
    })
    return b
  }

  const askButton = (v: Versions) => {
    const b = doc.createElement('button')
    b.type = 'button'
    b.className = 'uv-act'
    b.textContent = 'Ask HQ about this'
    b.title = 'Copies the situation as a question and opens Chat; paste it there'
    b.addEventListener('click', async () => {
      const copied = await backend.copy(askText(v))
      message = copied ? 'Copied. Paste it into Chat.' : 'Could not copy. Select the lines above and paste them into Chat.'
      await backend.openChat().catch(() => {})
      paintVersions()
    })
    return b
  }

  const loadVersions = async () => {
    try {
      local.versions = await backend.versions()
    } catch {
      // Asked again on the next click.
    }
    paintVersions()
    paint()
  }

  const openVersions = () => {
    showing = true
    void loadVersions()
  }

  const refresh = async () => {
    clearTimeout(timer)
    // Nobody sees the pill in a hidden window; the visibility handler below looks when it returns.
    if (doc.hidden) {
      timer = setTimeout(refresh, POLL_MS)
      return
    }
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
    if (last?.updated && !local.versions && !showing) openVersions()
    paint()
    timer = setTimeout(refresh, fastUntil ? FAST_MS : POLL_MS)
  }

  el.addEventListener('click', async () => {
    const pill = last ? pillFor(last, local) : null
    if (!pill) return
    if (pill.action === 'versions') return showing ? ((showing = false), paintVersions()) : openVersions()
    if (pill.action === 'seen') {
      await backend.seen().catch(() => {})
      showing = false
      paintVersions()
      return refresh()
    }
    if (pill.action === 'cancel_idle') {
      await backend.cancelIdle().catch(() => {})
      return refresh()
    }
    await tap(pill.action)
  })

  now.addEventListener('click', () => void tap('apply_anyway'))

  async function tap(action: Pill['action']): Promise<void> {
    if (action !== 'apply' && action !== 'apply_anyway' && action !== 'when_idle') return
    local.tapping = true
    local.tapError = null
    paint()
    try {
      const r = await backend.apply(action === 'apply_anyway', action === 'when_idle')
      if (r.outcome === 'waiting') {
        local.tapping = false
        local.helpers = null
        await refresh()
        return
      }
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
  }

  backend.onCheck(() => {
    local.upToDate = false
    fastUntil = Date.now() + FAST_FOR_MS
    void backend.check().then(refresh)
  })
  void backend.onVersions(() => openVersions())
  doc.addEventListener('visibilitychange', () => {
    if (doc.visibilityState === 'visible') void refresh()
  })
  void refresh()
}
