import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useId, useState } from 'react'
import { Dialog } from '~/components/ui/Dialog'
import { LoadFailed } from '~/components/settings/LoadFailed'
import { SettingsSkeleton } from '~/components/settings/SettingsSkeleton'
import { APP_KEYS_QUERY_KEY, defaultInbox, listAppKeys, makeAppKey, removeAppKey, shortFolder, type AppKey } from '~/lib/appNotesApi'
import { lastUsedText } from '~/lib/deviceSignIn'
import { getFolderList } from '~/lib/vaultApi'
import { t } from '~/strings'

const errorText = (e: unknown, fallback: string) => (e instanceof Error ? e.message : fallback)

/** One key's row: what it reads, where it saves, and when it was last used. */
export function AppKeyRow({ appKey, nowMs, onRemove }: { appKey: AppKey; nowMs: number; onRemove: () => void }) {
  const reads = appKey.folders.length ? appKey.folders.map(shortFolder).join(', ') : t('appnotes_reads_none')
  return (
    <li className="a-li">
      <div className="a-li-main">
        <b>{appKey.name}</b>
        {appKey.hold && <span className="hq-outbox-line a-warn-t">{t('appnotes_on_hold')}</span>}
        <span className="hq-outbox-line">{t('appnotes_reads', { folders: reads })}</span>
        <span className="hq-outbox-line">{t('appnotes_saves', { folder: shortFolder(appKey.inbox) })}</span>
        {appKey.include_private && <span className="hq-outbox-line">{t('appnotes_private_on')}</span>}
        <span className="hq-outbox-line">{t('appnotes_used', { when: lastUsedText(appKey.last_used_at, nowMs) })}</span>
      </div>
      <button type="button" className="a-btn quiet danger" onClick={onRemove}>
        {t('appnotes_remove_act')}
      </button>
    </li>
  )
}

/** The key, shown once, to be typed or pasted into the app. */
export function NewKeyPanel({ secret, onDone }: { secret: string; onDone: () => void }) {
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    await navigator.clipboard?.writeText(secret)
    setCopied(true)
  }
  return (
    <div className="a-card" role="status">
      <b>{t('appnotes_key_title')}</b>
      <code className="a-mono break-all select-all">{secret}</code>
      <p className="a-body-sm a-muted">{t('appnotes_key_once')}</p>
      <div className="a-card-actions">
        <button type="button" className="a-btn secondary" onClick={() => void copy()}>
          {copied ? t('appnotes_copied') : t('appnotes_copy')}
        </button>
        <button type="button" className="a-btn quiet" onClick={onDone}>
          {t('appnotes_done')}
        </button>
      </div>
    </div>
  )
}

function AddApp({ onMade }: { onMade: (secret: string) => void }) {
  const id = useId()
  const client = useQueryClient()
  const [name, setName] = useState('')
  const [picked, setPicked] = useState<string[]>([])
  const [inbox, setInbox] = useState<string | null>(null)
  const [includePrivate, setIncludePrivate] = useState(false)
  const folders = useQuery({ queryKey: ['vault', 'folders'], queryFn: getFolderList })
  const into = inbox ?? defaultInbox(name)

  const make = useMutation({
    mutationFn: () => makeAppKey({ name: name.trim(), folders: picked, inbox: into.trim(), include_private: includePrivate }),
    onSuccess: (made) => {
      setName('')
      setPicked([])
      setInbox(null)
      setIncludePrivate(false)
      onMade(made.key)
      void client.invalidateQueries({ queryKey: APP_KEYS_QUERY_KEY })
    },
  })

  const toggle = (folder: string) => setPicked((now) => (now.includes(folder) ? now.filter((f) => f !== folder) : [...now, folder]))

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault()
        make.mutate()
      }}
    >
      <h3 className="a-grp">{t('appnotes_add_title')}</h3>
      <div className="a-field">
        <label className="a-field-label" htmlFor={`${id}-name`}>{t('appnotes_name')}</label>
        <input id={`${id}-name`} className="a-input" value={name} maxLength={40} onChange={(e) => setName(e.target.value)} />
      </div>
      <fieldset className="flex flex-col gap-1">
        <legend className="a-field-label">{t('appnotes_folders')}</legend>
        {(folders.data?.folders ?? []).map((folder) => (
          <label key={folder} className="flex min-h-10 items-center gap-3">
            <input type="checkbox" checked={picked.includes(folder)} onChange={() => toggle(folder)} />
            <span className="a-body">{shortFolder(folder)}</span>
          </label>
        ))}
      </fieldset>
      <div className="a-field">
        <label className="a-field-label" htmlFor={`${id}-inbox`}>{t('appnotes_inbox')}</label>
        <input id={`${id}-inbox`} className="a-input" value={into} onChange={(e) => setInbox(e.target.value)} />
        <p className="a-body-sm a-muted">{t('appnotes_inbox_hint')}</p>
      </div>
      <label className="flex min-h-10 items-center gap-3">
        <input type="checkbox" checked={includePrivate} onChange={(e) => setIncludePrivate(e.target.checked)} />
        <span className="a-body">{t('appnotes_include_private')}</span>
      </label>
      {make.error !== null && (
        <p className="a-body-sm a-warn-t" role="alert">
          {errorText(make.error, t('appnotes_make_failed'))}
        </p>
      )}
      <div className="a-btns">
        <button type="submit" className="a-btn" disabled={make.isPending || !name.trim() || !into.trim()}>
          {t('appnotes_make')}
        </button>
      </div>
    </form>
  )
}

/** Settings > Apps that read notes: make a key for an app, see what each one may do, remove it. */
export function AppNotesSection() {
  const client = useQueryClient()
  const list = useQuery({ queryKey: APP_KEYS_QUERY_KEY, queryFn: listAppKeys, retry: 1 })
  const [secret, setSecret] = useState<string | null>(null)
  const [asking, setAsking] = useState<AppKey | null>(null)
  const remove = useMutation({
    mutationFn: (key: AppKey) => removeAppKey(key.id),
    onSuccess: () => {
      setAsking(null)
      void client.invalidateQueries({ queryKey: APP_KEYS_QUERY_KEY })
    },
  })

  if (list.isError && !list.data) {
    return <LoadFailed words="appnotes_load_failed" error={list.error} onRetry={() => void list.refetch()} />
  }
  if (!list.data) return <SettingsSkeleton label={t('settings_loading')} />

  const now = Date.now()
  return (
    <section className="flex flex-col gap-4">
      <p className="a-body">{t('appnotes_intro')}</p>
      {secret && <NewKeyPanel secret={secret} onDone={() => setSecret(null)} />}
      {list.data.keys.length === 0 ? (
        <p className="a-muted a-body-sm">{t('appnotes_none')}</p>
      ) : (
        <ul className="a-set">
          {list.data.keys.map((key) => (
            <AppKeyRow key={key.id} appKey={key} nowMs={now} onRemove={() => setAsking(key)} />
          ))}
        </ul>
      )}
      <AddApp onMade={setSecret} />
      {asking && (
        <Dialog
          kind="red"
          title={t('appnotes_remove_title', { app: asking.name })}
          body={t('appnotes_remove_body')}
          keepLabel={t('appnotes_remove_keep')}
          actLabel={t('appnotes_remove_act')}
          busyLabel={t('appnotes_removing')}
          busy={remove.isPending}
          error={remove.error === null ? null : errorText(remove.error, t('appnotes_remove_failed'))}
          onKeep={() => setAsking(null)}
          onAct={() => remove.mutate(asking)}
        />
      )}
    </section>
  )
}
