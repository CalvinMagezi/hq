import { Link } from '@tanstack/react-router'
import { useQueryClient } from '@tanstack/react-query'
import { Check, TriangleAlert } from 'lucide-react'
import { useEffect, useState } from 'react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { SecretRequestCard } from '~/components/ui/SecretRequestCard'
import { KibiinaWordsCard } from '~/components/ui/KibiinaWordsCard'
import { useKibiinaWords } from '~/lib/kibiinaApi'
import { PENDING_SECRETS_QUERY_KEY, SECRET_REQUEST_SOURCE, secretReceiptText, type SecretResolution } from '~/lib/secretsApi'
import { usePendingSecrets } from '~/lib/usePendingSecrets'
import { AWAY_LINES, INBOX_CARDS, isTrouble } from '~/lib/inboxSections'
import type { NotificationItem } from '~/lib/notificationsApi'
import { noticeWords } from '~/lib/noticeWords'
import { getPushState } from '~/lib/webPush'
import { clockTime } from '~/lib/time'
import { t } from '~/strings'
import { NotificationCard } from './NotificationCard'
import { BatchApproveDesk } from './BatchApproveDesk'
import { HandoffDesk } from './HandoffDesk'
import { NotifyCard } from './NotifyCard'
import type { InboxViewProps } from './InboxView'

/** One result: what happened, a line of detail that a tap unfolds, and a way in when there is something to open. */
function AwayLine({ notification: n, onOpenLink }: { notification: NotificationItem; onOpenLink: (link: string) => void }) {
  const [open, setOpen] = useState(false)
  const body = noticeWords(n.description, true)
  const trouble = isTrouble(n.title)
  const Icon = trouble ? TriangleAlert : Check
  const link = n.metadata.link
  const label = t('inbox_open_title', { title: n.title })
  const file = n.metadata.artifact_path ? (
    <Link to="/inbox/$id" params={{ id: n.id }} search={true} className="a-link" aria-label={label}>
      {t('inbox_open_line')}
    </Link>
  ) : null
  const page =
    !file && link ? (
      <button type="button" className="a-link" aria-label={label} onClick={() => onOpenLink(link)}>
        {t('inbox_open_line')}
      </button>
    ) : null
  return (
    <li className="hq-news-line" data-testid="away-line">
      <Icon className={`a-ic sm ${trouble ? 'a-warn-t' : 'hq-news-ok'}`} aria-hidden="true" />
      <button type="button" className="hq-news-text" aria-expanded={open} onClick={() => setOpen(!open)}>
        <b>{n.title}</b>
        {body && <span>{body}</span>}
      </button>
      {file}
      {page}
    </li>
  )
}

/** Whether this browser rings, so the quiet screen only promises what is true. */
function useRings(): boolean {
  const [rings, setRings] = useState(false)
  useEffect(() => {
    getPushState()
      .then((s) => setRings(s === 'on'))
      .catch(() => undefined)
  }, [])
  return rings
}

/**
 * The Inbox's first screen: what is stopped until the owner acts, then what happened while they were away. When nothing
 * waits it says so. No tabs and no counts of things that are not waiting; the rest is under Earlier and history.
 */
export function InboxHome(p: InboxViewProps) {
  const queryClient = useQueryClient()
  const rings = useRings()
  const [showAll, setShowAll] = useState(false)
  const pendingSecretsQuery = usePendingSecrets(true)
  const kibiinaWords = useKibiinaWords(true).data
  const [secretReceipts, setSecretReceipts] = useState<SecretResolution[]>([])
  const answered = new Set(secretReceipts.map((r) => r.request_id))
  const secrets = (pendingSecretsQuery.data ?? []).filter((req) => !answered.has(req.request_id))
  const handleSecretResolved = (res: SecretResolution) => {
    setSecretReceipts((prev) => (prev.some((r) => r.request_id === res.request_id) ? prev : [...prev, res]))
    void queryClient.invalidateQueries({ queryKey: PENDING_SECRETS_QUERY_KEY })
    p.onRefresh()
  }
  // A secret is asked on its own card, so its notification is not drawn twice.
  const mine = p.items.filter((n) => n.category !== SECRET_REQUEST_SOURCE)
  // The open item is never one folded away.
  const shown = showAll || mine.findIndex((n) => n.id === p.selected?.id) >= INBOX_CARDS ? mine : mine.slice(0, INBOX_CARDS)
  const folded = mine.length - shown.length
  const away = p.away ?? []
  const since = away.length > 0 ? clockTime(away[away.length - 1].created_at) : ''
  const quiet = mine.length === 0 && secrets.length === 0 && secretReceipts.length === 0 && !kibiinaWords
  const known = p.checkedAt !== null && !p.loadFailed

  return (
    <>
      <div className="hq-home-wrap">
        {p.loadFailed && !p.refreshing && (
          <div className="a-pad">
            <LoadFailed text={t(quiet && away.length === 0 ? 'inbox_load_failed' : 'inbox_stale')} onRetry={p.onRefresh} />
          </div>
        )}
        {!p.checkedAt && !p.loadFailed && quiet && (
          <p role="status" className="a-pad a-body-sm a-muted">
            {t('inbox_loading')}
          </p>
        )}
        <div className="hq-home">
          <section className="hq-home-needs" aria-label={t('inbox_tab_needs')}>
            <NotifyCard />
            {quiet && known && (
              <div className="a-empty" data-testid="inbox-quiet">
                <span className="hq-quiet-ic">
                  <Check className="a-ic" aria-hidden="true" />
                </span>
                <b>{t('inbox_nothing_needs_title')}</b>
                {rings && <p>{t('inbox_nothing_needs_body')}</p>}
              </div>
            )}
            {!quiet && (
              <>
                <h3 className="a-grp">{t('inbox_tab_needs')}</h3>
                <HandoffDesk items={mine} onDone={p.onRefresh} />
                <BatchApproveDesk items={mine} onDone={p.onRefresh} />
                {kibiinaWords && <KibiinaWordsCard waiting={kibiinaWords} />}
                {secretReceipts.map((res) => (
                  <section key={res.request_id} className="a-card" data-testid="secret-request-receipt" aria-label={t('secret_receipt_label')}>
                    <p className="text-xs break-words">{secretReceiptText(res)}</p>
                  </section>
                ))}
                {secrets.map((req) => (
                  <SecretRequestCard key={req.request_id} request={req} onResolved={handleSecretResolved} />
                ))}
                {shown.map((n) => (
                  <NotificationCard key={n.id} notification={n} selected={n.id === p.selected?.id} onAction={p.onAction} onAnswered={p.onAnswered} loadingAction={p.loadingAction} />
                ))}
                {folded ? (
                  <button type="button" className="a-btn quiet compact" onClick={() => setShowAll(true)}>
                    {t('needs_folded', { n: folded })}
                  </button>
                ) : null}
              </>
            )}
          </section>
          <div className="hq-home-side">
            {away.length > 0 && (
              <section aria-label={t('away_card_title')}>
                <h3 className="a-grp">
                  {t('away_card_title')}
                  <span className="hq-home-since">{t('activity_away_since', { time: since })}</span>
                </h3>
                <ul className="hq-news">
                  {away.slice(0, AWAY_LINES).map((n) => (
                    <AwayLine key={n.id} notification={n} onOpenLink={p.onOpenLink} />
                  ))}
                </ul>
              </section>
            )}
            <button type="button" className="hq-home-history a-link" onClick={() => p.onTab('all')}>
              {t('inbox_history_link')}
            </button>
          </div>
        </div>
      </div>
    </>
  )
}
