import { Fragment, useRef, useState } from 'react'
import { ChevronRight, Download, Globe, Plus } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { isLogin, signInGoing, siteName, type BrowserChoice, type KnownTool, type Lockbox, type LockboxItem } from '~/lib/lockboxApi'
import { insteadOf } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { ToolMark } from './LockboxMarks'
import { LockboxSignIn, type SignInShown } from './LockboxSignIn'

/** Website logins shown before the owner searches: an import can bring hundreds. */
const LOGINS_SHOWN = 8

export interface LockboxLoginsProps {
  box: Lockbox
  wide: boolean
  off: boolean
  signIn: SignInShown | null
  onSignIn: (name: string, where?: BrowserChoice) => void
  onAnswerSignIn: (card: string, yes: boolean) => void
  onCloseSignIn: () => void
  onOpen: (item: LockboxItem) => void
  onTool: (known: KnownTool) => void
  onNew: () => void
  /** The text of the file a password manager exported. */
  onImport: (csv: string) => void
}

/** Names and passwords for websites. HQ types them; nobody else ever has one, so there are no levels here. */
export function LockboxLogins({ box, wide, off, signIn, onSignIn, onAnswerSignIn, onCloseSignIn, onOpen, onTool, onNew, onImport }: LockboxLoginsProps) {
  const [find, setFind] = useState('')
  const picker = useRef<HTMLInputElement>(null)
  const logins = box.items.filter(isLogin)
  const whose = (i: LockboxItem) => box.accounts?.[i.name] ?? ''
  const found = logins.filter((i) => `${i.label} ${i.origins.join(' ')} ${whose(i)}`.toLowerCase().includes(find.trim().toLowerCase()))
  const more = Math.max(0, found.length - LOGINS_SHOWN)
  const long = LOGINS_SHOWN < logins.length
  const instead = insteadOf(box)
  // One sign-in at a time: the button waits while another is being looked for or asked about.
  const signing = signIn !== null && signIn.error === null && (signIn.run === null || signInGoing(signIn.run))
  return (
    <>
      <p className="a-body-sm a-muted">{t('lockbox_logins_intro')}</p>
      {box.imported && (
        <div className="a-card" role="status" data-testid="lockbox-imported">
          <span>{t('lockbox_imported', { ...box.imported })}</span>
          <b className="a-warn-t">{t('lockbox_import_delete')}</b>
        </div>
      )}
      {long && (
        <input className="a-input" type="search" value={find} onChange={(e) => setFind(e.target.value)} placeholder={t('lockbox_find')} aria-label={t('lockbox_find')} />
      )}
      {found.length > 0 && (
        <div className="a-set">
          {found.slice(0, LOGINS_SHOWN).map((i) => (
            <Fragment key={i.name}>
              <div className="a-li" data-testid="lockbox-item">
                <button type="button" className="lb-tool" aria-label={t('lockbox_login_open', { name: i.label })} onClick={() => onOpen(i)}>
                  <Globe className="a-ic a-muted" aria-hidden="true" />
                  <span className="a-li-main">
                    <b>{i.label}</b>
                    {whose(i) !== '' && <span>{whose(i)}</span>}
                    <span className={i.on ? undefined : 'a-warn-t'}>{i.on ? t('lockbox_only_on', { sites: i.origins.map(siteName).join(', ') }) : t('lockbox_off')}</span>
                  </span>
                </button>
                {i.on && !box.shut && !box.trouble && (
                  <button type="button" className="a-btn secondary compact" disabled={off || signing} aria-label={t('lockbox_sign_in_one', { name: i.label })} onClick={() => onSignIn(i.name)}>
                    {t(wide ? 'lockbox_sign_in' : 'lockbox_sign_in_short')}
                  </button>
                )}
              </div>
              {signIn?.name === i.name && (
                <LockboxSignIn shown={signIn} busy={off} onAnswer={onAnswerSignIn} onChoose={(where) => onSignIn(i.name, where)} onClose={onCloseSignIn} />
              )}
            </Fragment>
          ))}
        </div>
      )}
      {more !== 0 && <p className="a-body-sm a-muted">{t('lockbox_find_more', { count: more })}</p>}
      {instead && (
        <div className="lb-instead">
          <ToolMark label={instead.label} />
          <div className="a-li-main">
            <b>{t('lockbox_instead', { name: instead.label })}</b>
            <span>{t('lockbox_instead_body', { name: instead.label })}</span>
          </div>
          <button type="button" className="a-btn tonal compact" disabled={off} onClick={() => onTool(instead)}>{t('lockbox_connect_one', { name: instead.label })}</button>
        </div>
      )}
      <section aria-labelledby="lockbox-add-logins">
        <h3 id="lockbox-add-logins" className="a-grp">{t('lockbox_login_add')}</h3>
        <div className="a-set">
          <button type="button" className="a-li" disabled={off} onClick={() => picker.current?.click()}>
            <Download className="a-ic a-muted" aria-hidden="true" />
            <span className="a-li-main">
              <b>{t('lockbox_import')}</b>
              <span>{t('lockbox_import_body')}</span>
            </span>
            <ChevronRight className="a-ic a-muted" aria-hidden="true" />
          </button>
          <button type="button" className="a-li" disabled={off} onClick={onNew}>
            <Plus className="a-ic a-muted" aria-hidden="true" />
            <span className="a-li-main"><b>{t('lockbox_login_new')}</b></span>
            <ChevronRight className="a-ic a-muted" aria-hidden="true" />
          </button>
        </div>
        <input
          ref={picker}
          type="file"
          accept=".csv,text/csv"
          hidden
          onChange={(e) => {
            const file = e.target.files?.[0]
            e.target.value = ''
            if (file) void file.text().then(onImport)
          }}
        />
      </section>
    </>
  )
}

/** One website login: whose it is, where it may be typed, and turning it on, off or taking it out. */
export function LoginSheet({ box, item, off, busy, error, onSwitch, onRemove, onClose }: {
  box: Lockbox
  item: LockboxItem
  off: boolean
  busy: boolean
  error: string | null
  onSwitch: (on: boolean) => void
  onRemove: () => void
  onClose: () => void
}) {
  const [removing, setRemoving] = useState(false)
  const whose = box.accounts?.[item.name]
  return (
    <Sheet
      title={item.label}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        removing ? (
          <>
            <button type="button" className="a-btn secondary" onClick={() => setRemoving(false)}>{t('spend_cancel')}</button>
            <button type="button" className="a-btn danger" disabled={off} onClick={onRemove}>{t('lockbox_remove_yes')}</button>
          </>
        ) : (
          <>
            <button type="button" className="a-btn quiet danger" disabled={off} onClick={() => setRemoving(true)}>{t('lockbox_remove')}</button>
            <button type="button" className="a-btn secondary" disabled={off} onClick={() => onSwitch(!item.on)}>{t(item.on ? 'lockbox_switch_off' : 'lockbox_switch_on')}</button>
          </>
        )
      }
    >
      {whose && <p>{whose}</p>}
      <p className="a-muted a-body-sm">{t('lockbox_only_on', { sites: item.origins.map(siteName).join(', ') })}</p>
      {!item.on && <p className="a-warn-t a-body-sm" role="status">{t('lockbox_off')}</p>}
      <p className="a-muted a-body-sm">{t('lockbox_logins_intro')}</p>
      {error && <p role="alert" className="a-warn-t a-body-sm">{error}</p>}
    </Sheet>
  )
}
