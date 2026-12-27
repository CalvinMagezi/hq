import { useHQStore } from '~/store/hqStore'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ShieldQuestion } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { HqHttpError } from '~/lib/hqAuth'
import { stripCanDraw, trayHiddenOn, trayItems, trayLine, type TrayItem } from '~/lib/needsTray'
import { executeNotificationAction, fetchNotificationsClient, type NotificationActionOpts } from '~/lib/notificationsApi'
import { useRefreshOn } from '~/lib/useRefreshOn'
import type { WaitingCall } from '~/lib/waiting'
import { t } from '~/strings'
import { BatchApproveDesk } from './BatchApproveDesk'
import { NotificationCard } from './NotificationCard'
import { WaitingButtons } from './WaitingButtons'

/** The socket says when something moved, so the timer is only a fallback. */
const POLL_MS = 30_000
const LIST_LIMIT = 100
const HTTP_CONFLICT = 409
const QUERY_KEY = ['needs-tray']
const EVENTS = ['inbox:change', 'notification:badge_count', 'notification:resolved']

/**
 * The Needs you tray, on every page that does not already show these cards. Closed, it is a strip with
 * what has waited longest and its buttons. Open, it is a sheet over the current page with every item,
 * one at a time, on the same card as the Inbox. It only shows itself while something holds work up.
 */
export function NeedsTray({ pathname }: { pathname: string }) {
  const client = useQueryClient()
  const hidden = trayHiddenOn(pathname)
  const list = useQuery({
    queryKey: QUERY_KEY,
    queryFn: async () => {
      const res = await fetchNotificationsClient({ state: 'pending', limit: LIST_LIMIT })
      // The same answer carries the counts, so the Inbox badge is right on a page opened cold.
      useHQStore.getState().setNotificationCounts(res.unread_count, res.pending_approvals_count, res.unread_updates_count, res.away_count)
      return res.notifications
    },
    refetchInterval: POLL_MS,
    enabled: !hidden,
    retry: false,
  })
  const refresh = useCallback(() => (hidden ? undefined : client.invalidateQueries({ queryKey: QUERY_KEY })), [hidden, client])
  useRefreshOn(EVENTS, refresh)
  const [openId, setOpenId] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const lastIndex = useRef(0)
  useEffect(() => setOpenId(null), [pathname])

  const items = trayItems(list.data ?? [], pathname)
  const lead = items[0]
  if (hidden || !lead || (!lead.waiting.blocks && openId === null)) return null

  const reload = async () => {
    await client.invalidateQueries({ queryKey: QUERY_KEY })
    void client.invalidateQueries({ queryKey: ['chat-approvals'] })
  }
  const act = async (id: string, action: string, opts?: NotificationActionOpts) => {
    setBusy(`${action}-${id}`)
    try {
      await executeNotificationAction(id, action, opts)
    } finally {
      setBusy(null)
      await reload()
    }
  }
  const onStrip = async (item: TrayItem, call: WaitingCall) => {
    if (call.type !== 'action') return setOpenId(item.id)
    setFailed(false)
    try {
      await act(item.id, call.action)
    } catch (err) {
      // Another screen answered it first: nothing to say.
      if (!(err instanceof HqHttpError && err.status === HTTP_CONFLICT)) setFailed(true)
    }
  }

  // The open item is kept by id, so a list that moves under it does not change what is being read.
  // Once it is answered, the one that took its place shows.
  const found = items.findIndex((i) => i.id === openId)
  const index = found >= 0 ? found : Math.min(lastIndex.current, items.length - 1)
  lastIndex.current = index
  const current = items[index]
  const held = items.filter((i) => i.waiting.blocks).length

  return (
    <>
      {lead.waiting.blocks && (
        <section className="a-banner hq-needs-tray" role="region" aria-label={t('approval_banner_label')} data-testid="needs-tray">
          <ShieldQuestion className="a-ic" aria-hidden="true" />
          <span>
            <b className="a-body-sm-b">{lead.title}</b>
            <span className="a-cap a-muted hq-needs-tray-line">{trayLine(lead)}</span>
            {failed && <span role="alert" className="a-cap a-warn-t">{t('approval_banner_failed')}</span>}
            {/* Under the words, not beside them: on a narrow screen a third thing in the row squeezes them to nothing. */}
            {held > 1 && (
              <button type="button" className="a-btn quiet compact hq-needs-tray-more" onClick={() => setOpenId(lead.id)}>
                {t('approval_banner_more', { n: held - 1 })}
              </button>
            )}
          </span>
          {stripCanDraw(lead.waiting) ? (
            <WaitingButtons buttons={lead.waiting.buttons} disabled={busy !== null} onCall={(call) => void onStrip(lead, call)} />
          ) : (
            <button type="button" className="a-btn compact" onClick={() => setOpenId(lead.id)}>
              {t('approval_banner_review')}
            </button>
          )}
        </section>
      )}
      {openId !== null && (
        <Sheet title={t('inbox_tab_needs')} placement="side" onClose={() => setOpenId(null)}>
          <BatchApproveDesk items={items} onDone={() => void reload()} />
          <NotificationCard
            key={current.id}
            notification={current}
            onAction={act}
            onAnswered={() => void reload()}
            loadingAction={busy}
          />
          {items.length > 1 && (
            <nav className="hq-tray-steps">
              <button type="button" className="a-btn secondary compact" disabled={index === 0} onClick={() => setOpenId(items[index - 1].id)}>
                {t('tray_previous')}
              </button>
              <span className="a-cap a-muted">{t('tray_position', { n: index + 1, total: items.length })}</span>
              <button
                type="button"
                className="a-btn secondary compact"
                disabled={index === items.length - 1}
                onClick={() => setOpenId(items[index + 1].id)}
              >
                {t('tray_next')}
              </button>
            </nav>
          )}
        </Sheet>
      )}
    </>
  )
}
