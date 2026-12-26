import { useEffect, useId, useState, type FormEvent } from 'react'
import { Sheet } from '~/components/ui/Sheet'
import { lockboxApi, type BeginGoogle, type GooglePlace, type GoogleSignIn, type LockboxCaller } from '~/lib/lockboxApi'
import { chosenFrom } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { LockboxPick, type Picks } from './LockboxPick'

// The shape to copy, the same in every language.
const CLIENT_EXAMPLE = '1234-abc.apps.googleusercontent.com'

const HERE = ['native', 'local']

/** The owner's own client, seen on their computers. With more than one they pick. */
export function GoogleFound({ places, picked, disabled, onPick }: { places: GooglePlace[]; picked: GooglePlace; disabled: boolean; onPick: (p: GooglePlace) => void }) {
  return (
    <div className="a-card" role="status" data-testid="google-found">
      <b>{HERE.includes(picked.computer) ? t('lockbox_google_found_here') : t('lockbox_google_found', { computer: picked.computer })}</b>
      <span className="a-muted a-body-sm">{t('lockbox_google_found_body')}</span>
      {places.length > 1 && (
        <select className="a-input" aria-label={t('lockbox_google_client')} disabled={disabled} value={places.indexOf(picked)} onChange={(e) => onPick(places[Number(e.target.value)] ?? picked)}>
          {places.map((p, n) => (
            <option key={`${p.computer} ${p.setup}`} value={n}>{t('lockbox_google_found_which', { computer: p.computer, setup: p.setup })}</option>
          ))}
        </select>
      )}
    </div>
  )
}

/** Signing in to Google with the owner's own client. Google's page opens in a tab of its own and comes back to HQ by itself, or the owner pastes the address it stopped at. */
export function ConnectGoogle({ again, hasClient, callers, busy, error, onBegin, onFinish, onClose }: {
  /** The sign-in to renew; empty for a new one. */
  again: string
  hasClient: boolean
  callers: LockboxCaller[]
  busy: boolean
  error: string | null
  onBegin: BeginGoogle
  onFinish: (address: string) => void
  onClose: () => void
}) {
  const [clientId, setClientId] = useState('')
  const [secret, setSecret] = useState('')
  const [reach, setReach] = useState<GoogleSignIn['reach']>('read_and_save')
  const [url, setUrl] = useState<string | null>(null)
  const [address, setAddress] = useState('')
  const [otherClient, setOtherClient] = useState(!hasClient)
  const [picks, setPicks] = useState<Picks>({})
  const [places, setPlaces] = useState<GooglePlace[]>([])
  const [from, setFrom] = useState<GooglePlace | null>(null)
  // Only the first time: later sign-ins use the client that is in the Lockbox.
  useEffect(() => {
    if (hasClient) return
    let gone = false
    lockboxApi.googleFound().then((found) => {
      if (gone || !found[0]) return
      setPlaces(found)
      setFrom(found[0])
    }, () => {}) // Without an answer the owner types it, as before.
    return () => { gone = true }
  }, [hasClient])
  const id = useId()
  const wholeFile = clientId.trim().startsWith('{')
  const typed = clientId.trim() !== ''
  // What the owner has begun to type wins over what HQ found meanwhile.
  const found = typed ? null : from
  const ready = url !== null ? address.trim() !== '' : found ? true : typed ? wholeFile || secret.trim() !== '' : hasClient

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!ready || busy) return
    if (url !== null) {
      onFinish(address.trim())
      return
    }
    const to = await onBegin({ again, client_id: clientId.trim(), client_secret: secret.trim(), from: found ?? undefined, reach, agents: again === '' ? chosenFrom(callers, picks, false) : undefined })
    if (to === null) return
    setClientId('')
    setSecret('')
    setUrl(to)
    window.open(to, '_blank', 'noopener,noreferrer')
  }

  return (
    <Sheet
      title={t('lockbox_google')}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="a-btn secondary" disabled={busy} onClick={onClose}>
            {t('spend_cancel')}
          </button>
          <button type="submit" form={id} className="a-btn" disabled={busy || !ready}>
            {url !== null ? t('lockbox_google_paste_done') : t('lockbox_google_go')}
          </button>
        </>
      }
    >
      <form id={id} onSubmit={(e) => void submit(e)} autoComplete="off" className="flex flex-col gap-3">
        {url === null ? (
          <>
            <p className="a-muted">{t('lockbox_google_body')}</p>
            {found && <GoogleFound places={places} picked={found} disabled={busy} onPick={setFrom} />}
            {otherClient && !found && <div className="a-field">
              <label className="a-field-label" htmlFor={`${id}-client`}>{t('lockbox_google_client')}</label>
              <input id={`${id}-client`} className="a-input a-mono" value={clientId} onChange={(e) => setClientId(e.target.value)} placeholder={CLIENT_EXAMPLE} spellCheck={false} />
              <span className="a-muted a-body-sm">{t(hasClient ? 'lockbox_google_client_kept' : 'lockbox_google_client_hint')}</span>
            </div>}
            {typed && !wholeFile && (
              <div className="a-field">
                <label className="a-field-label" htmlFor={`${id}-secret`}>{t('lockbox_google_secret')}</label>
                <input id={`${id}-secret`} type="password" autoComplete="off" spellCheck={false} className="a-input a-mono" value={secret} onChange={(e) => setSecret(e.target.value)} />
              </div>
            )}
            <div className="a-field">
              <label className="a-field-label" htmlFor={`${id}-reach`}>{t('lockbox_google_reach')}</label>
              <select id={`${id}-reach`} className="a-input" value={reach} onChange={(e) => setReach(e.target.value as GoogleSignIn['reach'])}>
                <option value="read_and_save">{t('lockbox_google_save')}</option>
                <option value="read">{t('lockbox_google_read')}</option>
              </select>
            </div>
            {(!otherClient || found) && <button type="button" className="a-btn quiet self-start" onClick={() => { setOtherClient(true); setFrom(null) }}>{t('lockbox_google_other_client')}</button>}
            {again === '' && <LockboxPick callers={callers} picks={picks} disabled={busy} onPick={setPicks} />}
          </>
        ) : (
          <>
            <p className="a-body-sm">{t('lockbox_google_waiting')}</p>
            <a className="a-btn secondary self-start" href={url} target="_blank" rel="noopener noreferrer">{t('lockbox_google_go')}</a>
            <div className="a-field">
              <label className="a-field-label" htmlFor={`${id}-address`}>{t('lockbox_google_paste')}</label>
              <input id={`${id}-address`} className="a-input a-mono" value={address} onChange={(e) => setAddress(e.target.value)} spellCheck={false} />
            </div>
          </>
        )}
        {error && <p role="alert" className="a-warn-t a-body-sm">{error}</p>}
      </form>
    </Sheet>
  )
}
