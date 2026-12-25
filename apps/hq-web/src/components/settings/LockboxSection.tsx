import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { SettingsSkeleton } from '~/components/settings/SettingsSkeleton'
import { useHqAnswers } from '~/lib/connection'
import { LOCKBOX_QUERY_KEY, lockboxApi, type Begin, type Done, type LockboxChange, type SetAgain } from '~/lib/lockboxApi'
import { t } from '~/strings'
import { LockboxView } from './LockboxView'

/** Settings > Lockbox: loads it and runs each change. Every change answers with the whole of it. */
export function LockboxSection() {
  const client = useQueryClient()
  const reachable = useHqAnswers()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [google, setGoogle] = useState<string | null>(null)
  const [tool, setTool] = useState<string | null>(null)
  const box = useQuery({ queryKey: LOCKBOX_QUERY_KEY, queryFn: lockboxApi.show, retry: 1 })

  const run = async (change: LockboxChange, done?: Done) => {
    setBusy(true)
    setError(null)
    try {
      client.setQueryData(LOCKBOX_QUERY_KEY, await change())
      done?.()
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : t('memory_action_failed'))
    } finally {
      setBusy(false)
    }
  }

  /** Begins a sign-in: the address to open, or null when HQ said no. */
  const begin = async (at: Begin) => {
    setBusy(true)
    setError(null)
    try {
      return await at()
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : t('memory_action_failed'))
      return null
    } finally {
      setBusy(false)
    }
  }
  const show = (set: SetAgain): SetAgain => (again) => {
    setError(null)
    set(again)
    // The browser may have come back to HQ in its own tab, which this page does not hear about.
    if (again === null) void box.refetch()
  }

  if (!box.data) {
    return box.error ? (
      <div className="a-card" role="status">
        <b>{t('lockbox_load_failed')}</b>
        <span className="a-muted">{t('settings_failed_body')}</span>
        <button type="button" className="a-btn secondary" onClick={() => void box.refetch()}>
          {t('settings_try_again')}
        </button>
      </div>
    ) : (
      <SettingsSkeleton label={t('settings_loading')} />
    )
  }
  return (
    <LockboxView
      box={box.data}
      busy={busy}
      canChange={reachable}
      error={error}
      adding={adding}
      onAdding={(on) => {
        setError(null)
        setAdding(on)
      }}
      onAdd={(key) => void run(() => lockboxApi.put(key), () => setAdding(false))}
      onRemove={(name) => void run(() => lockboxApi.remove(name))}
      onSwitch={(name, on) => void run(() => lockboxApi.setOn(name, on))}
      onShut={(shut) => void run(() => lockboxApi.setShut(shut))}
      google={google}
      onGoogle={show(setGoogle)}
      onBeginGoogle={(s) => begin(() => lockboxApi.connectGoogle(s))}
      onFinishGoogle={(address) => void run(() => lockboxApi.finishGoogle(address), () => setGoogle(null))}
      tool={tool}
      onTool={show(setTool)}
      onBeginTool={(s) => begin(() => lockboxApi.connectTool(s))}
      onFinishTool={(address) => void run(() => lockboxApi.finishTool(address), () => setTool(null))}
      onImport={(csv) => void run(() => lockboxApi.importLogins(csv))}
      onDisallow={(p) => void run(() => lockboxApi.disallow(p))}
    />
  )
}
