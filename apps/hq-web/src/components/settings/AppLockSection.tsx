import { useEffect, useState } from 'react'
import { fetchLockStatus, lockNow, refusalLine, removePin, savePin, validPin, type LockStatus, type UnlockOutcome } from '~/lib/appLock'
import { t } from '~/strings'

type Mode = 'idle' | 'set' | 'change' | 'remove'

function PinInput({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="a-body-sm flex flex-col gap-1">
      {label}
      <input
        className="a-input a-mono"
        type="password"
        inputMode="numeric"
        autoComplete="off"
        pattern="[0-9]*"
        maxLength={8}
        value={value}
        onChange={(e) => onChange(e.target.value.replace(/[^0-9]/g, ''))}
      />
    </label>
  )
}

/** Settings, Safety: set, change or turn off the app lock, or lock now. */
export function AppLockSection() {
  const [status, setStatus] = useState<LockStatus | null>(null)
  const [mode, setMode] = useState<Mode>('idle')
  const [current, setCurrent] = useState('')
  const [pin, setPin] = useState('')
  const [again, setAgain] = useState('')
  const [line, setLine] = useState('')
  const [busy, setBusy] = useState(false)

  const load = () => void fetchLockStatus().then(setStatus).catch(() => undefined)
  useEffect(load, [])

  const reset = (next: Mode) => {
    setMode(next)
    setCurrent('')
    setPin('')
    setAgain('')
    setLine('')
  }

  const save = async () => {
    if (mode === 'remove') {
      setBusy(true)
      const outcome = await removePin(current).catch((): UnlockOutcome => ({ kind: 'unreachable' }))
      setBusy(false)
      if (outcome.kind !== 'open') return setLine(refusalLine(outcome))
      reset('idle')
      setLine(t('lock_removed'))
      return load()
    }
    if (!validPin(pin)) return setLine(t('lock_pin_short'))
    if (pin !== again) return setLine(t('lock_pins_differ'))
    setBusy(true)
    const outcome = await savePin(pin, mode === 'change' ? current : '').catch((): UnlockOutcome => ({ kind: 'unreachable' }))
    setBusy(false)
    if (outcome.kind !== 'open') return setLine(refusalLine(outcome))
    reset('idle')
    setLine(t('lock_saved'))
    load()
  }

  if (!status) return null
  return (
    <section className="a-card mx-4 mb-3" aria-labelledby="hq-lock-section">
      <b className="a-body-b" id="hq-lock-section">
        {t('lock_section')}
      </b>
      <p className="a-body-sm">{status.set ? t('lock_section_on', { minutes: status.awayMinutes }) : t('lock_section_off')}</p>
      {mode === 'idle' ? (
        <div className="flex flex-wrap gap-2">
          {status.set ? (
            <>
              <button type="button" className="a-btn compact" onClick={lockNow}>
                {t('lock_lock_now')}
              </button>
              <button type="button" className="a-btn secondary compact" onClick={() => reset('change')}>
                {t('lock_change')}
              </button>
              <button type="button" className="a-btn secondary compact" onClick={() => reset('remove')}>
                {t('lock_remove')}
              </button>
            </>
          ) : (
            <button type="button" className="a-btn compact" onClick={() => reset('set')}>
              {t('lock_set')}
            </button>
          )}
        </div>
      ) : (
        <form
          className="flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            void save()
          }}
        >
          {mode !== 'set' && <PinInput label={t('lock_current_pin')} value={current} onChange={setCurrent} />}
          {mode !== 'remove' && (
            <>
              <PinInput label={t('lock_new_pin')} value={pin} onChange={setPin} />
              <PinInput label={t('lock_repeat_pin')} value={again} onChange={setAgain} />
            </>
          )}
          <div className="flex gap-2">
            <button type="submit" className="a-btn compact" disabled={busy}>
              {mode === 'remove' ? t('lock_remove') : t('lock_save')}
            </button>
            <button type="button" className="a-btn secondary compact" onClick={() => reset('idle')}>
              {t('lock_cancel')}
            </button>
          </div>
        </form>
      )}
      {line && (
        <p className="a-body-sm" role="status">
          {line}
        </p>
      )}
    </section>
  )
}
