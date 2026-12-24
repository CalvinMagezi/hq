import { useCallback, useEffect, useState } from 'react'
import { useRefreshOn } from '~/lib/useRefreshOn'
import {
  extendWalkAway,
  fetchWalkAway,
  leftWords,
  minutesLeft,
  stopWalkAway,
  type WalkAwayStatus,
} from '~/lib/walkAwayApi'
import { t } from '~/strings'
import { clockTime } from '~/lib/time'

const TICK_MS = 30_000
// HQ announces a start, an extension and a stop; the inbox change covers an end it raised by itself.
const EVENTS = ['walk_away:change', 'inbox:change'] as const

export interface WalkAway {
  status: WalkAwayStatus | null
  /** Minutes left, counted on this screen between answers from HQ. */
  left: number
  busy: boolean
  /** The last call did not reach HQ; nothing changed. */
  failed: boolean
  extend: () => void
  stop: () => void
}

type Reply = Promise<WalkAwayStatus>

/** A walk-away started from an older phone app (docs/techdebt/walk-away-old-phone.md); new ones use Skip permissions. No poll: read on open, on reconnect, on HQ's change events and when it should have ended. */
export function useWalkAway(connected: boolean): WalkAway {
  const [status, setStatus] = useState<WalkAwayStatus | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)

  const read = useCallback(() => {
    // A dropped connection does not end walking away: keep what was last known.
    fetchWalkAway()
      .then((s) => {
        setStatus(s)
        setNow(Date.now())
      })
      .catch(() => undefined)
  }, [])

  useEffect(() => {
    if (connected) read()
  }, [connected, read])
  useRefreshOn(EVENTS, read)

  const endsAt = status?.active ? status.ends_at : undefined
  useEffect(() => {
    if (endsAt === undefined) return
    const tick = () => {
      setNow(Date.now())
      if (Date.now() >= endsAt * 1000) read()
    }
    const timer = setInterval(tick, TICK_MS)
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [endsAt, read])

  const call = useCallback((run: () => Reply) => {
    setBusy(true)
    setFailed(false)
    return run()
      .then((s) => {
        setStatus(s)
        setNow(Date.now())
      })
      .catch(() => setFailed(true))
      .finally(() => setBusy(false))
  }, [])

  return {
    status,
    left: endsAt === undefined ? 0 : minutesLeft(endsAt, now),
    busy,
    failed,
    extend: () => void call(extendWalkAway),
    stop: () => void call(stopWalkAway),
  }
}

/** The line under the chat head while walking away: time left, when it ends, +1 h and Stop. Nothing while off. */
export function WalkAwayStrip({ walk }: { walk: WalkAway }) {
  const endsAt = walk.status?.active ? walk.status.ends_at : undefined
  if (endsAt === undefined) return null
  const time = clockTime(endsAt * 1000)
  return (
    <div className="a-banner hq-walk-strip" role="status" data-testid="walk-away-strip">
      <span>
        <b className="hq-block">{t('walk_away_on_label', { left: leftWords(walk.left) })}</b>
        <span className="a-muted">{t('walk_away_strip', { time })}</span>
        {walk.failed && <span className="hq-block a-warn-t">{t('walk_away_failed')}</span>}
      </span>
      <button type="button" className="a-btn secondary compact" disabled={walk.busy} onClick={walk.extend}>
        {t('walk_away_plus')}
      </button>
      <button type="button" className="a-btn quiet compact" disabled={walk.busy} onClick={walk.stop}>
        {t('walk_away_stop')}
      </button>
    </div>
  )
}
