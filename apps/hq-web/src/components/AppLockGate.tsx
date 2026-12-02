import { useCallback, useEffect, useRef, useState } from 'react'
import { Delete, Lock, Check } from 'lucide-react'
import { awayTooLong, fetchLockStatus, lockNow, lockWasSet, MAX_PIN, onLockNow, onUnlockChange, refusalLine, unlockToken, unlockWithPin } from '~/lib/appLock'
import { t } from '~/strings'
import './appLock.css'

const DIGITS = ['1', '2', '3', '4', '5', '6', '7', '8', '9']

function addDigit(pin: string, digit: string): string {
  return pin.length < MAX_PIN ? pin + digit : pin
}

/** A number pad, big enough for a thumb, so no keyboard opens on a small phone. Typing on a real keyboard works too. */
export function PinPad({ busy, onSubmit, label }: { busy: boolean; onSubmit: (pin: string) => void; label: string }) {
  const [pin, setPin] = useState('')
  const add = useCallback((d: string) => setPin((p) => addDigit(p, d)), [])
  const drop = useCallback(() => setPin((p) => p.slice(0, -1)), [])
  const submit = useCallback(() => {
    if (pin.length === 0 || busy) return
    onSubmit(pin)
    setPin('')
  }, [pin, busy, onSubmit])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (busy) return
      if (/^[0-9]$/.test(e.key)) add(e.key)
      else if (e.key === 'Backspace') drop()
      else if (e.key === 'Enter') submit()
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [add, drop, submit, busy])
  return (
    <div className="hq-pin">
      <p className="a-body" id="hq-pin-label">
        {label}
      </p>
      <div className="hq-pin-dots" aria-live="polite" aria-label={`${pin.length}`}>
        {Array.from({ length: Math.max(4, pin.length) }, (_, i) => (
          <span key={i} className={`hq-pin-dot${i < pin.length ? ' on' : ''}`} />
        ))}
      </div>
      <div className="hq-pin-pad" role="group" aria-labelledby="hq-pin-label">
        {DIGITS.map((d) => (
          <button key={d} type="button" className="hq-pin-key" disabled={busy} onClick={() => add(d)} aria-label={t('lock_digit', { digit: d })}>
            {d}
          </button>
        ))}
        <button type="button" className="hq-pin-key" disabled={busy || pin.length === 0} onClick={drop} aria-label={t('lock_delete_digit')}>
          <Delete className="a-ic" aria-hidden="true" />
        </button>
        <button type="button" className="hq-pin-key" disabled={busy} onClick={() => add('0')} aria-label={t('lock_digit', { digit: '0' })}>
          0
        </button>
        <button type="button" className="hq-pin-key go" disabled={busy || pin.length < 4} onClick={submit} aria-label={t('lock_title')}>
          <Check className="a-ic" aria-hidden="true" />
        </button>
      </div>
    </div>
  )
}

/** Covers the app until the PIN is typed, when a PIN is set: on open, after minutes away, and on Lock now. */
export function AppLockGate() {
  const [locked, setLocked] = useState(false)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<string | null>(null)
  const away = useRef(5)
  const lockSet = useRef(false)
  const hiddenAt = useRef<number | null>(null)

  useEffect(() => {
    // Until HQ answers, an app that had a lock is treated as locked: offline is not a way in.
    if (lockWasSet() && !unlockToken()) setLocked(true)
    lockSet.current = lockWasSet()
    fetchLockStatus()
      .then((s) => {
        away.current = s.awayMinutes
        lockSet.current = s.set
        setLocked(s.set && !s.unlocked)
      })
      .catch(() => undefined)
  }, [])

  useEffect(() => onLockNow(() => setLocked(lockSet.current || lockWasSet())), [])

  // An unlock the server ended (idle, restart, a new PIN elsewhere) locks this app too.
  useEffect(
    () =>
      onUnlockChange(() => {
        if (!unlockToken() && (lockSet.current || lockWasSet())) setLocked(true)
      }),
    [],
  )

  useEffect(() => {
    const onVisibility = () => {
      if (document.visibilityState === 'hidden') {
        hiddenAt.current = Date.now()
        return
      }
      if (awayTooLong(hiddenAt.current, Date.now(), away.current) && (lockSet.current || lockWasSet())) lockNow()
      hiddenAt.current = null
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => document.removeEventListener('visibilitychange', onVisibility)
  }, [])

  const submit = async (pin: string) => {
    setBusy(true)
    setMessage(null)
    const outcome = await unlockWithPin(pin)
    setBusy(false)
    if (outcome.kind === 'open') {
      setLocked(false)
      return
    }
    setMessage(refusalLine(outcome))
  }

  if (!locked) return null
  return (
    <div className="hq-lock" role="dialog" aria-modal="true" aria-labelledby="hq-lock-title">
      <Lock className="a-ic" aria-hidden="true" />
      <h1 className="a-h2" id="hq-lock-title">
        {t('lock_title')}
      </h1>
      <PinPad busy={busy} onSubmit={(pin) => void submit(pin)} label={t('lock_enter_pin')} />
      <p className="a-body-sm a-warn-t hq-lock-msg" role="alert">
        {message ?? ' '}
      </p>
      <p className="a-cap a-muted">{t('lock_forgot')}</p>
    </div>
  )
}
