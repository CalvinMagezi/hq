import { useCallback, useEffect, useState } from 'react'
import { Clock } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { useRefreshOn } from '~/lib/useRefreshOn'
import {
  MIN_MINUTES,
  MORNING_HOUR,
  ONE_HOUR,
  THREE_HOURS,
  extendWalkAway,
  fetchWalkAway,
  leftWords,
  minutesLeft,
  minutesUntil,
  startWalkAway,
  stopWalkAway,
  type WalkAwayStatus,
} from '~/lib/walkAwayApi'
import { t } from '~/strings'

const TICK_MS = 30_000
const NOTE_MAX = 200
// HQ announces a start, an extension and a stop; the inbox change covers an end it raised by itself.
const EVENTS = ['walk_away:change', 'inbox:change'] as const

export interface WalkAway {
  status: WalkAwayStatus | null
  /** Minutes left, counted on this screen between answers from HQ. */
  left: number
  busy: boolean
  /** The last call did not reach HQ; nothing changed. */
  failed: boolean
  clearFailed: () => void
  /** Resolves to false when HQ could not be reached. */
  start(minutes: number, note: string): Promise<boolean>
  extend: () => void
  stop: () => void
}

type Reply = Promise<WalkAwayStatus>

/** Walk-away mode for the chat head. No poll: read on open, on reconnect, on HQ's change events and when it should have ended. */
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
        return true
      })
      .catch(() => {
        setFailed(true)
        return false
      })
      .finally(() => setBusy(false))
  }, [])

  const max = status?.max_minutes
  return {
    status,
    left: endsAt === undefined ? 0 : minutesLeft(endsAt, now),
    busy,
    failed,
    clearFailed: useCallback(() => setFailed(false), []),
    start: (minutes, note) => call(() => startWalkAway(Math.min(Math.max(minutes, MIN_MINUTES), max ?? minutes), note)),
    extend: () => void call(extendWalkAway),
    stop: () => void call(stopWalkAway),
  }
}

/** The chat head's clock, green while walking away. */
export function WalkAwayButton({ walk, onClick }: { walk: WalkAway; onClick: () => void }) {
  if (!walk.status) return null
  const on = walk.status.active
  const words = on ? t('walk_away_on_label', { left: leftWords(walk.left) }) : t('walk_away_open')
  return (
    <button type="button" className="a-ib sm" aria-label={words} title={words} aria-pressed={on} onClick={onClick}>
      <Clock className={`a-ic sm${on ? ' hq-walk-on' : ''}`} aria-hidden="true" />
    </button>
  )
}

/** The line under the chat head while walking away: time left, when it ends, +1 h and Stop. Nothing while off. */
export function WalkAwayStrip({ walk }: { walk: WalkAway }) {
  const endsAt = walk.status?.active ? walk.status.ends_at : undefined
  if (endsAt === undefined) return null
  const time = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' }).format(new Date(endsAt * 1000))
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

/** Pick how long, add a note if wanted; each choice starts at once. The floor, as HQ lists it, sits under the choices. */
export function WalkAwaySheet({ walk, onClose }: { walk: WalkAway; onClose: () => void }) {
  const [note, setNote] = useState('')
  const status = walk.status
  const begin = (minutes: number) => void walk.start(minutes, note).then((ok) => ok && onClose())
  const choice = (label: string, minutes: () => number) => (
    <button type="button" className="a-btn secondary" disabled={walk.busy} onClick={() => begin(minutes())}>
      {label}
    </button>
  )
  return (
    <Sheet title={t('walk_away_sheet_title')} onClose={onClose} busy={walk.busy}>
      <div className="flex flex-col gap-3">
        <p className="a-body-sm a-muted">{t('walk_away_sheet_body')}</p>
        <div className="grid grid-cols-2 gap-2">
          {choice(t('walk_away_1h'), () => ONE_HOUR)}
          {choice(t('walk_away_3h'), () => THREE_HOURS)}
        </div>
        {choice(t('walk_away_until_morning'), () => minutesUntil(MORNING_HOUR, new Date()))}
        <input
          className="a-input"
          value={note}
          maxLength={NOTE_MAX}
          placeholder={t('walk_away_note_hint')}
          aria-label={t('walk_away_note_hint')}
          onChange={(e) => setNote(e.target.value)}
        />
        {walk.failed && (
          <p className="a-body-sm a-warn-t" role="alert">
            {t('walk_away_failed')}
          </p>
        )}
        {status && status.floor.length > 0 && (
          <>
            <h3 className="a-h3">{t('walk_away_floor_title')}</h3>
            <ul className="a-body-sm a-muted">
              {status.floor.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </>
        )}
      </div>
    </Sheet>
  )
}
