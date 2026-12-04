import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { t } from '~/strings'
import { useWSOptional } from '~/context/WebSocketContext'
import { topicsApi, type TopicsConfig } from '~/lib/topicsApi'
import { daysWords, minutesWords } from '~/lib/topicWords'

/** The settings rows themselves, apart from where the config comes from, so they can be drawn from a value. */
export function TopicsSettingsRows({ config, busy, failed, onSwitch }: { config: TopicsConfig; busy: boolean; failed: boolean; onSwitch: (on: boolean) => void }) {
  return (
    <>
      <h3 className="a-grp">{t('topic_set_title')}</h3>
      <div className="a-set">
        <div className="a-li">
          <div className="a-li-main">
            <b id="st-topics-label">{t('topic_set_switch')}</b>
            <span>{t('topic_set_switch_line')}</span>
          </div>
          <button type="button" role="switch" className="a-sw" aria-checked={config.enabled} aria-labelledby="st-topics-label" aria-busy={busy || undefined} disabled={busy} onClick={() => onSwitch(!config.enabled)} />
        </div>
        {/* Read-only: the server owns these times. */}
        <div className="a-li">
          <div className="a-li-main">
            <b>{t('topic_set_fold_after')}</b>
            <span>{t('topic_set_fold_after_line')}</span>
          </div>
          <span className="a-body-sm a-muted">{minutesWords(config.foldAfterMinutes)}</span>
        </div>
        <div className="a-li">
          <div className="a-li-main">
            <b>{t('topic_set_settle_after')}</b>
            <span>{t('topic_set_settle_after_line')}</span>
          </div>
          <span className="a-body-sm a-muted">{daysWords(config.settleAfterDays)}</span>
        </div>
      </div>
      <p className="a-muted a-body-sm">{t('topic_set_note')}</p>
      {failed && (
        <p role="alert" className="a-body-sm a-warn-t">
          {t('topic_set_failed')}
        </p>
      )}
    </>
  )
}

/**
 * The topics switch and the times it runs on. Shown only when the server speaks the contract: an old server (404) has
 * nothing to switch, so the page looks as it did. The switch is shared by every device, since the server holds it.
 */
export function TopicsSettings() {
  const connected = useWSOptional()?.connected ?? false
  const client = useQueryClient()
  const key = ['topics', 'config', connected]
  const q = useQuery({ queryKey: key, queryFn: topicsApi.config, enabled: connected, staleTime: Number.POSITIVE_INFINITY, retry: false })
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const config = q.data ?? null
  if (!config) return null
  const change = async (on: boolean) => {
    setBusy(true)
    setFailed(false)
    try {
      client.setQueryData(key, await topicsApi.setEnabled(on))
    } catch {
      setFailed(true)
    } finally {
      setBusy(false)
    }
  }
  return <TopicsSettingsRows config={config} busy={busy} failed={failed} onSwitch={(on) => void change(on)} />
}
