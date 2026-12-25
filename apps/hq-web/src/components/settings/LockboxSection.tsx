import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { SettingsSkeleton } from '~/components/settings/SettingsSkeleton'
import { useHqAnswers } from '~/lib/connection'
import { LOCKBOX_QUERY_KEY, lockboxApi, type Done, type LockboxChange } from '~/lib/lockboxApi'
import { t } from '~/strings'
import { LockboxView } from './LockboxView'

/** Settings > Lockbox: loads it and runs each change. Every change answers with the whole of it. */
export function LockboxSection() {
  const client = useQueryClient()
  const reachable = useHqAnswers()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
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
      onDisallow={(p) => void run(() => lockboxApi.disallow(p))}
    />
  )
}
