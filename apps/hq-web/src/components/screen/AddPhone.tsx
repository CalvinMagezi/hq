import { useState, type FormEvent } from 'react'
import { failWords } from '~/lib/failWords'
import { addPhone, keepHqOut, restorePhone, type ScreenComputer } from '~/lib/screenApi'
import { t } from '~/strings'

/** Joining a computer to a phone over Wi-Fi, from what the phone's Wireless debugging screen shows. */
export function AddPhone({ computers, nameOf, onAdded }: { computers: ScreenComputer[]; nameOf: (host: string) => string; onAdded: () => void }) {
  const able = computers.filter((c) => c.adb)
  const [picked, setPicked] = useState<string | undefined>(undefined)
  const [address, setAddress] = useState('')
  const [pairPort, setPairPort] = useState('')
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [words, setWords] = useState<string | null>(null)
  const host = able.find((c) => c.host === picked)?.host ?? able[0]?.host
  if (!host) return null

  const add = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setWords(null)
    try {
      const out = await addPhone(host, { address: address.trim(), pair_port: pairPort.trim(), code: code.trim() })
      // A code is good once, so it is not left in the box.
      setCode('')
      setPairPort('')
      setWords(t(out.this_phone ? 'screen_add_phone_done_self' : 'screen_add_phone_done'))
      onAdded()
    } catch (failed) {
      setWords(failWords(failed))
    } finally {
      setBusy(false)
    }
  }

  const field = (label: string, value: string, set: (v: string) => void, mode: 'text' | 'numeric') => (
    <label className="hq-screen-field a-body-sm">
      {label}
      <input value={value} onChange={(e) => set(e.target.value)} inputMode={mode} autoComplete="off" autoCapitalize="off" spellCheck={false} />
    </label>
  )

  return (
    <details className="hq-screen-add">
      <summary className="a-body-sm">{t('screen_add_phone')}</summary>
      <form onSubmit={(e) => void add(e)}>
        <p className="hq-screen-note a-body-sm">{t('screen_add_phone_help')}</p>
        <p className="hq-screen-note a-body-sm">{t('screen_add_phone_help_code')}</p>
        {able.length > 1 && (
          <div className="hq-screen-pick" role="group" aria-label={t('screen_add_phone_computer')}>
            {able.map((c) => (
              <button key={c.host} type="button" className={`a-btn compact ${c.host === host ? 'tonal' : 'quiet'}`} aria-pressed={c.host === host} onClick={() => setPicked(c.host)}>
                {nameOf(c.host)}
              </button>
            ))}
          </div>
        )}
        {field(t('screen_add_phone_address'), address, setAddress, 'text')}
        {field(t('screen_add_phone_pair_port'), pairPort, setPairPort, 'text')}
        {field(t('screen_add_phone_code'), code, setCode, 'numeric')}
        <button type="submit" className="a-btn compact" disabled={busy || !address.trim()}>
          {t(busy ? 'screen_add_phone_busy' : 'screen_add_phone_go')}
        </button>
        {words && (
          <p className="hq-screen-note a-body-sm" role="status">
            {words}
          </p>
        )}
      </form>
    </details>
  )
}

/** A button that says, under it, how it went. */
function Told({ label, busyLabel, help, run }: { label: string; busyLabel: string; help?: string; run(): Promise<string> }) {
  const [busy, setBusy] = useState(false)
  const [words, setWords] = useState<string | null>(null)
  const press = async () => {
    setBusy(true)
    setWords(null)
    try {
      setWords(await run())
    } catch (failed) {
      setWords(failWords(failed))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="hq-screen-told">
      {help && <p className="hq-screen-note a-body-sm">{help}</p>}
      <button type="button" className="a-btn compact secondary" disabled={busy} onClick={() => void press()}>
        {busy ? busyLabel : label}
      </button>
      {words && (
        <p className="hq-screen-note a-body-sm" role="status">
          {words}
        </p>
      )}
    </div>
  )
}

/** One tap for each computer that lost the phone it runs on. */
export function RestorePhones({ computers, nameOf, onRestored }: { computers: ScreenComputer[]; nameOf: (host: string) => string; onRestored: () => void }) {
  return computers
    .filter((c) => c.restore)
    .map((c) => (
      <Told
        key={c.host}
        label={t('screen_restore_phone')}
        busyLabel={t('screen_restore_phone_busy')}
        help={t('screen_restore_phone_help', { name: nameOf(c.host) })}
        run={async () => {
          await restorePhone(c.host)
          onRestored()
          return t('screen_restore_phone_done')
        }}
      />
    ))
}

/** Adding the app in front on a phone to the ones HQ does not look at or touch. */
export function KeepOut({ host, phone }: { host: string; phone: string }) {
  return <Told key={`${host}/${phone}`} label={t('screen_keep_out')} busyLabel={t('screen_keep_out')} run={async () => t('screen_keep_out_done', { app: (await keepHqOut(host, phone)).app })} />
}
