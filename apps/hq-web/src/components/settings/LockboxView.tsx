import { useId, useState, type FormEvent } from 'react'
import { Sheet } from '~/components/ui/Sheet'
import { unixToMs } from '~/lib/connectorApi'
import { isGoogle, nameFrom, siteName, sitesFrom, whoName, type Lockbox, type LockboxPermission, type NewKey, type BeginGoogle } from '~/lib/lockboxApi'
import { dateByAge } from '~/lib/time'
import { t } from '~/strings'
import { ConnectGoogle } from './ConnectGoogle'

// Shapes to copy, the same in every language.
const SITE_EXAMPLE = 'api.example.com'
const HEADER_EXAMPLE = 'X-Api-Key'

type SendKind = 'bearer' | 'header' | 'basic'

/** A key is typed here and goes straight to HQ. It is dropped from the page the moment it is sent. */
function AddKey({ box, busy, error, onAdd, onClose }: {
  box: Lockbox
  busy: boolean
  error: string | null
  onAdd: (key: NewKey) => void
  onClose: () => void
}) {
  const [label, setLabel] = useState('')
  const [sites, setSites] = useState('')
  const [send, setSend] = useState<SendKind>('bearer')
  const [header, setHeader] = useState('')
  const [values, setValues] = useState<Record<string, string>>({})
  const id = useId()
  const name = nameFrom(label)
  const replace = box.items.some((i) => i.name === name)
  const fields = send === 'basic' ? (['username', 'password'] as const) : (['key'] as const)
  const words = { key: t('lockbox_key'), username: t('lockbox_username'), password: t('lockbox_password') }
  const ready =
    name !== '' && sitesFrom(sites).length > 0 && fields.every((f) => (values[f] ?? '').trim() !== '') && (send !== 'header' || header.trim() !== '')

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
    })
    setValues({})
  }

  return (
    <Sheet
      title={t('lockbox_add_title')}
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
          <span className="a-muted a-body-sm">{t('lockbox_sites_hint')}</span>
        </div>
        <div className="a-field">
          <label className="a-field-label" htmlFor={`${id}-send`}>{t('lockbox_send')}</label>
          <select id={`${id}-send`} className="a-input" value={send} onChange={(e) => { setSend(e.target.value as SendKind); setValues({}) }}>
            <option value="bearer">{t('lockbox_send_bearer')}</option>
            <option value="header">{t('lockbox_send_header')}</option>
            <option value="basic">{t('lockbox_send_basic')}</option>
          </select>
        </div>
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
        {error && <p role="alert" className="a-warn-t a-body-sm">{error}</p>}
      </form>
    </Sheet>
  )
}

export interface LockboxViewProps {
  box: Lockbox
  busy: boolean
  canChange: boolean
  error: string | null
  adding: boolean
  onAdding: (on: boolean) => void
  onAdd: (key: NewKey) => void
  onRemove: (name: string) => void
  onSwitch: (name: string, on: boolean) => void
  onShut: (shut: boolean) => void
  onDisallow: (p: LockboxPermission) => void
  /** The Google sign-in being made: a name to renew, empty for a new one, null for none. */
  google: string | null
  onGoogle: (again: string | null) => void
  onBeginGoogle: BeginGoogle
  onFinishGoogle: (address: string) => void
  nowMs?: number
}

/** Settings > Lockbox: what is in it and where each key may go, who else may use it, and what used it. */
export function LockboxView({ box, busy, canChange, error, adding, onAdding, onAdd, onRemove, onSwitch, onShut, onDisallow, google, onGoogle, onBeginGoogle, onFinishGoogle, nowMs = Date.now() }: LockboxViewProps) {
  const [removing, setRemoving] = useState<string | null>(null)
  const off = busy || !canChange
  const labelOf = (name: string) => box.items.find((i) => i.name === name)?.label ?? name
  return (
    <div className="flex flex-col gap-4">
      <p className="a-body-sm a-muted">{t('lockbox_intro')}</p>
      {error && !adding && google === null && <p role="alert" className="a-body-sm a-warn-t">{error}</p>}

      {box.shut ? (
        <div className="a-card" data-testid="lockbox-shut">
          <b>{t('lockbox_is_shut')}</b>
          <span className="a-muted">{t('lockbox_is_shut_body')}</span>
          <button type="button" className="a-btn" disabled={off} onClick={() => onShut(false)}>{t('lockbox_open')}</button>
        </div>
      ) : (
        box.trouble && <p role="status" className="a-body-sm a-warn-t">{box.trouble}</p>
      )}

      <section aria-labelledby="lockbox-items" className="flex flex-col gap-2">
        <h3 id="lockbox-items" className="a-grp">{t('lockbox_items')}</h3>
        {box.items.length === 0 ? (
          <p className="a-body-sm a-muted">{t('lockbox_empty')}</p>
        ) : (
          <div className="a-set">
            {box.items.map((i) => (
              <div key={i.name} className="a-li" data-testid="lockbox-item">
                <div className="a-li-main">
                  <b>{i.label}</b>
                  <span>{t('lockbox_only_to', { sites: i.origins.map(siteName).join(', ') })}</span>
                  {!i.on && <span className="a-warn-t">{t('lockbox_off')}</span>}
                </div>
                {removing === i.name ? (
                  <>
                    <button type="button" className="a-btn quiet" onClick={() => setRemoving(null)}>{t('spend_cancel')}</button>
                    <button type="button" className="a-btn quiet danger" disabled={off} onClick={() => { setRemoving(null); onRemove(i.name) }}>{t('lockbox_remove_yes')}</button>
                  </>
                ) : (
                  <>
                    {isGoogle(i) && <button type="button" className="a-btn quiet" disabled={off} onClick={() => onGoogle(i.name)}>{t('lockbox_google_again')}</button>}
                    <button type="button" className="a-btn quiet" disabled={off} onClick={() => onSwitch(i.name, !i.on)}>{i.on ? t('lockbox_switch_off') : t('lockbox_switch_on')}</button>
                    <button type="button" className="a-btn quiet danger" disabled={off} aria-label={t('lockbox_remove_one', { name: i.label })} onClick={() => setRemoving(i.name)}>{t('lockbox_remove')}</button>
                  </>
                )}
              </div>
            ))}
          </div>
        )}
        <div className="flex flex-wrap gap-2">
          <button type="button" className="a-btn secondary" disabled={off} onClick={() => onGoogle('')}>{t('lockbox_google')}</button>
          <button type="button" className="a-btn secondary" disabled={off} onClick={() => onAdding(true)}>{t('lockbox_add')}</button>
        </div>
      </section>

      {box.permissions.length > 0 && (
        <section aria-labelledby="lockbox-who" className="flex flex-col gap-2">
          <h3 id="lockbox-who" className="a-grp">{t('lockbox_who')}</h3>
          <div className="a-set">
            {box.permissions.map((p) => (
              <div key={`${JSON.stringify(p.who)} ${p.item}`} className="a-li" data-testid="lockbox-permission">
                <div className="a-li-main">
                  <b>{whoName(p.who)}</b>
                  <span>{t(p.access === 'read' ? 'lockbox_may_read' : 'lockbox_may_change', { name: labelOf(p.item) })}</span>
                </div>
                <button type="button" className="a-btn quiet danger" disabled={off} onClick={() => onDisallow(p)}>{t('grants_revoke')}</button>
              </div>
            ))}
          </div>
        </section>
      )}

      {box.uses.length > 0 && (
        <section aria-labelledby="lockbox-uses" className="flex flex-col gap-2">
          <h3 id="lockbox-uses" className="a-grp">{t('lockbox_uses')}</h3>
          <div className="a-set">
            {box.uses.map((u, n) => (
              <div key={`${u.at}-${n}`} className="a-li">
                <div className="a-li-main">
                  <b>{labelOf(u.item)}</b>
                  <span>{[u.who, u.what, u.ok ? null : t('lockbox_refused'), dateByAge(unixToMs(u.at), nowMs)].filter(Boolean).join(' · ')}</span>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {!box.shut && box.items.length > 0 && (
        <button type="button" className="a-btn quiet danger self-start" disabled={off} onClick={() => onShut(true)}>{t('lockbox_shut_now')}</button>
      )}
      {adding && <AddKey box={box} busy={busy} error={error} onAdd={onAdd} onClose={() => onAdding(false)} />}
      {google !== null && (
        <ConnectGoogle again={google} hasClient={box.items.some(isGoogle)} busy={busy} error={error} onBegin={onBeginGoogle} onFinish={onFinishGoogle} onClose={() => onGoogle(null)} />
      )}
    </div>
  )
}
