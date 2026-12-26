import { useId, useState, type FormEvent } from 'react'
import { Sheet } from '~/components/ui/Sheet'
import { loginNameFrom, nameFrom, sitesFrom, type Lockbox, type NewKey } from '~/lib/lockboxApi'
import { chosenFrom } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { LockboxPick, type Picks } from './LockboxPick'

// Shapes to copy, the same in every language.
const SITE_EXAMPLE = 'api.example.com'
const HEADER_EXAMPLE = 'X-Api-Key'

type SendKind = 'bearer' | 'header' | 'basic' | 'typed'

/** A key is typed here and goes straight to HQ. It is dropped from the page the moment it is sent. */
export function AddKey({ box, login = false, busy, error, onAdd, onClose }: {
  box: Lockbox
  /** A website login, asked for from the Logins tab. */
  login?: boolean
  busy: boolean
  error: string | null
  onAdd: (key: NewKey) => void
  onClose: () => void
}) {
  const [label, setLabel] = useState('')
  const [sites, setSites] = useState('')
  const [send, setSend] = useState<SendKind>(login ? 'typed' : 'bearer')
  const [header, setHeader] = useState('')
  const [values, setValues] = useState<Record<string, string>>({})
  const [picks, setPicks] = useState<Picks>({})
  const id = useId()
  const typed = send === 'typed'
  const name = typed ? loginNameFrom(label) : nameFrom(label)
  const replace = box.items.some((i) => i.name === name)
  const fields = send === 'basic' || typed ? (['username', 'password'] as const) : (['key'] as const)
  const words = { key: t('lockbox_key'), username: t('lockbox_username'), password: t('lockbox_password') }
  const ready =
    name !== '' && sitesFrom(sites).length > 0 && fields.every((f) => (values[f] ?? '').trim() !== '') && (send !== 'header' || header.trim() !== '')

  const callers = box.callers ?? []
  // A login is never given to an agent, and a key put in again keeps what the owner chose for it.
  const withLevels = !typed && !replace && callers.length > 0

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!ready || busy) return
    onAdd({
      name,
      label: label.trim(),
      sites: sitesFrom(sites),
      send_as: send === 'header' ? `header:${header.trim()}` : send,
      values: Object.fromEntries(fields.map((f) => [f, (values[f] ?? '').trim()])),
      replace,
      agents: withLevels ? chosenFrom(callers, picks, true) : undefined,
    })
    setValues({})
  }

  return (
    <Sheet
      title={t(login ? 'lockbox_login_new' : 'lockbox_add_title')}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="a-btn secondary" disabled={busy} onClick={onClose}>
            {t('spend_cancel')}
          </button>
          <button type="submit" form={id} className="a-btn" disabled={busy || !ready}>
            {replace ? t('lockbox_replace') : t('lockbox_save')}
          </button>
        </>
      }
    >
      <form id={id} onSubmit={submit} autoComplete="off" className="flex flex-col gap-3">
        <div className="a-field">
          <label className="a-field-label" htmlFor={`${id}-label`}>{t('lockbox_label')}</label>
          <input id={`${id}-label`} className="a-input" value={label} onChange={(e) => setLabel(e.target.value)} placeholder={t('lockbox_label_example')} />
          {replace && <span className="a-warn-t a-body-sm">{t('lockbox_replaces', { name })}</span>}
        </div>
        <div className="a-field">
          <label className="a-field-label" htmlFor={`${id}-sites`}>{t('lockbox_sites')}</label>
          <input id={`${id}-sites`} className="a-input" value={sites} onChange={(e) => setSites(e.target.value)} placeholder={SITE_EXAMPLE} spellCheck={false} />
          <span className="a-muted a-body-sm">{t(typed ? 'lockbox_site_page_hint' : 'lockbox_sites_hint')}</span>
        </div>
        {!login && (
          <div className="a-field">
            <label className="a-field-label" htmlFor={`${id}-send`}>{t('lockbox_send')}</label>
            <select id={`${id}-send`} className="a-input" value={send} onChange={(e) => { setSend(e.target.value as SendKind); setValues({}) }}>
              <option value="bearer">{t('lockbox_send_bearer')}</option>
              <option value="header">{t('lockbox_send_header')}</option>
              <option value="basic">{t('lockbox_send_basic')}</option>
            </select>
          </div>
        )}
        {send === 'header' && (
          <div className="a-field">
            <label className="a-field-label" htmlFor={`${id}-header`}>{t('lockbox_header')}</label>
            <input id={`${id}-header`} className="a-input a-mono" value={header} onChange={(e) => setHeader(e.target.value)} placeholder={HEADER_EXAMPLE} spellCheck={false} />
          </div>
        )}
        {fields.map((f) => (
          <div key={f} className="a-field">
            <label className="a-field-label" htmlFor={`${id}-${f}`}>{words[f]}</label>
            <input
              id={`${id}-${f}`}
              type="password"
              autoComplete="off"
              spellCheck={false}
              className="a-input a-mono"
              value={values[f] ?? ''}
              onChange={(e) => setValues((v) => ({ ...v, [f]: e.target.value }))}
            />
          </div>
        ))}
        <p className="a-muted a-body-sm">{t('lockbox_keeps')}</p>
        {withLevels && <LockboxPick callers={callers} apiKey picks={picks} disabled={busy} onPick={setPicks} />}
        {error && <p role="alert" className="a-warn-t a-body-sm">{error}</p>}
      </form>
    </Sheet>
  )
}
