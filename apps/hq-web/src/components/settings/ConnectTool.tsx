import { useId, useState, type FormEvent } from 'react'
import { Sheet } from '~/components/ui/Sheet'
import { TOOL_OPEN, type BeginTool, type KnownTool, type LockboxCaller, type LockboxItem } from '~/lib/lockboxApi'
import { chosenFrom } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { LockboxPick, type Picks } from './LockboxPick'

// The shape to copy, the same in every language.
const URL_EXAMPLE = 'https://mcp.example.com/mcp'

/** Connecting a tool that has an MCP server. Its own page opens in a tab of its own and comes back to HQ by itself, or the owner pastes the address it stopped at. */
export function ConnectTool({ again, known, callers, busy, error, onBegin, onFinish, onClose }: {
  /** The sign-in to renew; none for a new one. */
  again?: LockboxItem
  /** One HQ knows the address of: there is nothing to type. */
  known?: KnownTool
  callers: LockboxCaller[]
  busy: boolean
  error: string | null
  onBegin: BeginTool
  onFinish: (address: string) => void
  onClose: () => void
}) {
  const [label, setLabel] = useState(again?.label ?? known?.label ?? '')
  const [url, setUrl] = useState(known?.url ?? '')
  const [ownIdea, setOwnIdea] = useState(true)
  const [ownClient, setOwnClient] = useState(false)
  const [clientId, setClientId] = useState('')
  const [secret, setSecret] = useState('')
  const [to, setTo] = useState<string | null>(null)
  const [address, setAddress] = useState('')
  const [picks, setPicks] = useState<Picks>({})
  const id = useId()
  const name = label.trim()
  const open = to === TOOL_OPEN
  const typed = name !== '' && url.trim() !== '' && (!ownClient || clientId.trim() !== '')
  const ready = to !== null ? address.trim() !== '' : again !== undefined || typed

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!ready || busy || open) return
    if (to !== null) {
      onFinish(address.trim())
      return
    }
    const next = await onBegin(
      again
        ? { again: again.name }
        : { label: name, url: url.trim(), client_id: ownClient ? clientId.trim() : '', client_secret: ownClient ? secret.trim() : '', on_its_own: ownIdea, agents: chosenFrom(callers, picks, false) },
    )
    if (next === null) return
    setSecret('')
    setTo(next)
    if (next !== TOOL_OPEN) window.open(next, '_blank', 'noopener,noreferrer')
  }

  return (
    <Sheet
      title={name && (again || known) ? t('lockbox_connect_one', { name }) : t('lockbox_tool')}
      placement={known ? 'center' : 'side'}
      busy={busy}
      onClose={onClose}
      footer={
        open ? (
          <button type="button" className="a-btn" onClick={onClose}>{t('close')}</button>
        ) : (
          <>
            <button type="button" className="a-btn secondary" disabled={busy} onClick={onClose}>
              {t('spend_cancel')}
            </button>
            <button type="submit" form={id} className="a-btn" disabled={busy || !ready}>
              {to !== null ? t('lockbox_google_paste_done') : name ? t('lockbox_tool_go', { name }) : t('lockbox_tool_go_unnamed')}
            </button>
          </>
        )
      }
    >
      <form id={id} onSubmit={(e) => void submit(e)} autoComplete="off" className="flex flex-col gap-3">
        {open && <p role="status">{t('lockbox_tool_open', { name })}</p>}
        {to === null && <p className="a-muted">{again || known ? t('lockbox_connect_body', { name }) : t('lockbox_tool_body')}</p>}
        {to === null && again === undefined && !known && (
          <>
            <div className="a-field">
              <label className="a-field-label" htmlFor={`${id}-name`}>{t('lockbox_tool_name')}</label>
              <input id={`${id}-name`} className="a-input" value={label} onChange={(e) => setLabel(e.target.value)} />
            </div>
            <div className="a-field">
              <label className="a-field-label" htmlFor={`${id}-url`}>{t('lockbox_tool_url')}</label>
              <input id={`${id}-url`} className="a-input a-mono" value={url} onChange={(e) => setUrl(e.target.value)} placeholder={URL_EXAMPLE} spellCheck={false} />
              <span className="a-muted a-body-sm">{t('lockbox_tool_url_hint')}</span>
            </div>
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={ownClient} onChange={(e) => setOwnClient(e.target.checked)} />
              <span>{t('lockbox_tool_client')}</span>
            </label>
            {ownClient && (
              <>
                <div className="a-field">
                  <label className="a-field-label" htmlFor={`${id}-client`}>{t('lockbox_google_client')}</label>
                  <input id={`${id}-client`} className="a-input a-mono" value={clientId} onChange={(e) => setClientId(e.target.value)} spellCheck={false} />
                </div>
                <div className="a-field">
                  <label className="a-field-label" htmlFor={`${id}-secret`}>{t('lockbox_tool_secret')}</label>
                  <input id={`${id}-secret`} type="password" autoComplete="off" spellCheck={false} className="a-input a-mono" value={secret} onChange={(e) => setSecret(e.target.value)} />
                </div>
              </>
            )}
          </>
        )}
        {to === null && again === undefined && (
          <>
            <LockboxPick callers={callers} picks={picks} disabled={busy} onPick={setPicks} />
            <label className="flex items-center gap-2">
              <input type="checkbox" checked={ownIdea} onChange={(e) => setOwnIdea(e.target.checked)} />
              <span>{t('lockbox_tool_own')}</span>
            </label>
          </>
        )}
        {to !== null && !open && (
          <>
            <p className="a-body-sm">{t('lockbox_tool_waiting', { name })}</p>
            <a className="a-btn secondary self-start" href={to} target="_blank" rel="noopener noreferrer">{t('lockbox_tool_go', { name })}</a>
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
