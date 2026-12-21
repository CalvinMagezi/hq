import { useCallback, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ShieldQuestion } from 'lucide-react'
import { allowLabel, allowTone } from '~/components/ui/ApprovalCard'
import { bannerCanAllow, bannerHiddenOn, bannerLine, bannerRequests } from '~/lib/approvalBanner'
import { HqHttpError } from '~/lib/hqAuth'
import { executeNotificationAction, fetchNotificationsClient, type NotificationItem } from '~/lib/notificationsApi'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { t } from '~/strings'

const POLL_MS = 8_000
const LIST_LIMIT = 50
const HTTP_CONFLICT = 409
const QUERY_KEY = ['approval-banner']

/**
 * A waiting approval, on every page that does not already show one. HQ says what the banner may offer
 * (`reach.places.app`): Decline and Allow once, or Decline and Review when the request must be read first.
 * Answering here answers the same item as the chat card, the Inbox and the phone.
 */
export function ApprovalBanner({ pathname }: { pathname: string }) {
  const client = useQueryClient()
  const hidden = bannerHiddenOn(pathname)
  const list = useQuery({
    queryKey: QUERY_KEY,
    queryFn: async () => (await fetchNotificationsClient({ state: 'pending', limit: LIST_LIMIT })).notifications,
    refetchInterval: POLL_MS,
    enabled: !hidden,
    retry: false,
  })
  const refresh = useCallback(() => (hidden ? undefined : client.invalidateQueries({ queryKey: QUERY_KEY })), [hidden, client])
  useRefreshOn(['inbox:change'], refresh)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const waiting = bannerRequests(list.data ?? [])
  const top = waiting[0]
  if (hidden || !top) return null

  const answer = async (item: NotificationItem, action: 'approve' | 'reject') => {
    setBusy(true)
    setFailed(false)
    try {
      await executeNotificationAction(item.id, action)
    } catch (err) {
      // Another screen answered it first: nothing to say.
      if (!(err instanceof HqHttpError && err.status === HTTP_CONFLICT)) setFailed(true)
    } finally {
      setBusy(false)
      await client.invalidateQueries({ queryKey: QUERY_KEY })
      void client.invalidateQueries({ queryKey: ['chat-approvals'] })
    }
  }

  const approval = top.metadata.approval
  return (
    <section className="a-banner hq-approval-banner" role="region" aria-label={t('approval_banner_label')} data-testid="approval-banner">
      <ShieldQuestion className="a-ic" aria-hidden="true" />
      <span>
        <b className="a-body-sm-b">{top.reach?.line ? top.title : t('approval_banner_label')}</b>
        <span className="a-cap a-muted hq-approval-banner-line">{bannerLine(top)}</span>
        {waiting.length > 1 && <span className="a-cap a-muted"> · {t('approval_banner_more', { n: waiting.length - 1 })}</span>}
        {failed && <span role="alert" className="a-cap a-warn-t"> · {t('approval_banner_failed')}</span>}
      </span>
      <button type="button" className="a-btn safe compact" disabled={busy} onClick={() => void answer(top, 'reject')}>
        {t('notice_action_decline')}
      </button>
      {bannerCanAllow(top) ? (
        <button
          type="button"
          className={allowTone(approval?.loses) === 'danger' ? 'a-btn danger compact' : 'a-btn secondary compact'}
          disabled={busy}
          onClick={() => void answer(top, 'approve')}
        >
          {allowLabel(approval?.loses, approval?.verb)}
        </button>
      ) : (
        <Link to="/inbox/$id" params={{ id: top.id }} className="a-btn secondary compact">
          {t('approval_banner_review')}
        </Link>
      )}
    </section>
  )
}
