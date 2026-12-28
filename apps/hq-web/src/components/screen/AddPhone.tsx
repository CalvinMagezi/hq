import { useState, type FormEvent } from 'react'
import { failWords } from '~/lib/failWords'
import { addPhone, type ScreenComputer } from '~/lib/screenApi'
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
