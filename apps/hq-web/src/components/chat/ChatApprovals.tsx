import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { ChevronRight, X } from 'lucide-react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ApprovalCard } from '~/components/ui/ApprovalCard'
import { SandboxGrantCard } from '~/components/ui/SandboxGrantCard'
import { SecretRequestCard } from '~/components/ui/SecretRequestCard'
import {
  PENDING_SECRETS_QUERY_KEY,
  listPendingSecrets,
  secretReceiptText,
  type SecretResolution,
} from '~/lib/secretsApi'
import { DialogAnswer, openDialog } from '~/components/notifications/DialogAnswer'
import { AskAnswer, openAsk } from '~/components/notifications/AskAnswer'
import { WaitingButtons } from '~/components/notifications/WaitingButtons'
import { SignOffActions, signOffKind } from '~/components/notifications/SignOffItem'
import { ReviewedSafeButton } from './ReviewedSafeButton'
import { HqHttpError } from '~/lib/hqAuth'
import { approvalsForThread, liveAndStubs, mustReadFirst, otherChatApprovals, runsSomething, splitSaid } from '~/lib/chatApprovals'
import { executeNotificationAction, fetchNotificationsClient, type NotificationItem, type ThreadRefresh } from '~/lib/notificationsApi'
import {
  SANDBOX_GRANTS_QUERY_KEY,
  SANDBOX_RULES_QUERY_KEY,
  SANDBOX_STARTERS_QUERY_KEY,
  SANDBOX_SUMMARY_QUERY_KEY,
  isSandboxGrantNotification,
  listSandboxGrants,
  listSandboxStarters,
  parseSandboxGrantNotification,
  type SandboxGrant,
  type SandboxGrantProfile,
} from '~/lib/sandboxGrantsApi'
import { toastAlert } from '~/lib/toast'
import { paneShowsRequests } from '~/lib/workPane'
import { useWorkPane, usePane } from '~/store/workPaneStore'
import { useHQStore } from '~/store/hqStore'
import { useLiveRunning } from '~/store/threadStore'
import { useWS } from '~/context/WebSocketContext'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { t, tn } from '~/strings'
import { clockTime } from '~/lib/time'

type ApprovalAction =
  | 'approve'
  | 'allow_task'
  | 'allow_repo'
  | 'allow_login_repo'
  | 'allow_starter'
  | 'approve_site'
  | 'approve_folder'
  | 'approve_pattern'
  | 'approve_rule'
  | 'resume_helper'
  | 'stop_helper'
  | 'reject'
  | 'dismiss'

/** Fallbacks only: the socket says when something changed (see the events below). */
export const APPROVALS_FALLBACK_MS = 30_000
export const SECRETS_IDLE_FALLBACK_MS = 180_000
/** A new, answered or put-back item, here or on another screen. */
export const APPROVAL_EVENTS = ['inbox:change', 'notification:resolved', 'notification:restored'] as const
export const SECRET_EVENTS = ['secret_request_created', 'secret_request_resolved'] as const
/** Answered cards kept on screen with their outcome, newest first, so the slot never fills with old answers. */
const RESOLVED_SHOWN = 3
/** Delay before an answered approval card clears itself from the slot above the composer. */
export const RESOLVED_DISMISS_MS = 8_000
const HTTP_CONFLICT = 409

interface Props {
  threadId: string | null
  /** Sessions this chat watches, so their sandbox-grants requests appear here too. */
  sessionIds?: string[]
  /** The last turn ended while HQ waits for the owner's yes. */
  waiting: boolean
  /** Asks HQ to finish in this chat once the request was answered after it stopped waiting. */
  onKeepGoing: () => void
  /** What the slot holds when no approval wants it: an approval always wins the one slot above the box. */
  otherwise?: ReactNode
  /** Id of the newest saved message actually rendered in this chat, sent as `through` on review. */
  reviewedThrough?: string
  /** True while a reply is streaming in this chat; hides ReviewedSafeButton while true. */
  streaming?: boolean
  /** Refreshes the chat messages when the server answers 409 on review. */
  onRefreshThread?: ThreadRefresh
}

/** The owner approvals of this chat: the same items as the Inbox, so answering in either answers both. */
export function ChatApprovals({ threadId, sessionIds = [], waiting, onKeepGoing, otherwise, reviewedThrough, streaming = false, onRefreshThread }: Props) {
  const client = useQueryClient()
  // Called first: after `streaming ||` the hook would be skipped during a reply and crash React.
  const running = useLiveRunning(threadId)
  const isStreaming = streaming || !!running
  const key = ['chat-approvals', threadId]
  const list = useQuery({
    queryKey: key,
    queryFn: async () => {
      const res = await fetchNotificationsClient({ state: 'all', limit: 100 })
      // The same answer carries the counts, so the Needs you pill drops as soon as a card is answered here.
      useHQStore.getState().setNotificationCounts(res.unread_count, res.pending_approvals_count, res.unread_updates_count)
      return res.notifications
    },
    enabled: !!threadId,
    refetchInterval: APPROVALS_FALLBACK_MS,
  })
  const pendingSecretsQuery = useQuery({
    queryKey: PENDING_SECRETS_QUERY_KEY,
    queryFn: listPendingSecrets,
    enabled: !!threadId,
    // A secret is asked for mid-reply or by a running helper, and is rare: the socket says so, this only covers a missed event.
    refetchInterval: (q) => ((q.state.data?.length ?? 0) > 0 ? APPROVALS_FALLBACK_MS : SECRETS_IDLE_FALLBACK_MS),
    retry: false,
  })
  const refreshList = useCallback(
    () => (threadId ? client.invalidateQueries({ queryKey: ['chat-approvals', threadId] }) : undefined),
    [threadId, client],
  )
  const refreshSecrets = useCallback(
    () => (threadId ? client.invalidateQueries({ queryKey: PENDING_SECRETS_QUERY_KEY }) : undefined),
    [threadId, client],
  )
  useRefreshOn(APPROVAL_EVENTS, refreshList)
  useRefreshOn(SECRET_EVENTS, refreshSecrets)
  // Events sent while the socket was down are gone, so a reconnect looks once.
  const { connected } = useWS()
  const wasConnected = useRef(connected)
  useEffect(() => {
    if (connected && !wasConnected.current) {
      void refreshList()
      void refreshSecrets()
    }
    wasConnected.current = connected
  }, [connected, refreshList, refreshSecrets])
  const [secretReceipts, setSecretReceipts] = useState<SecretResolution[]>([])
  const [busy, setBusy] = useState<string | null>(null)
  const [errors, setErrors] = useState<Record<string, string | null>>({})
  // What the owner answered here, so the card stays in place with its outcome briefly instead of vanishing at once.
  const [outcomes, setOutcomes] = useState<Record<string, 'approved' | 'denied'>>({})
  // Resolved cards dismissed manually or after RESOLVED_DISMISS_MS; outcomes stay so pending/Keep going keep working.
  const [dismissed, setDismissed] = useState<Record<string, true>>({})
  const seenPending = useRef<Set<string>>(new Set())
  const timersRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map())
  const prevThread = useRef(threadId)

  const clearTimers = () => {
    for (const timer of timersRef.current.values()) clearTimeout(timer)
    timersRef.current.clear()
  }

  const dismissResolved = (id: string) => {
    const timer = timersRef.current.get(id)
    if (timer !== undefined) {
      clearTimeout(timer)
      timersRef.current.delete(id)
    }
    setDismissed((prev) => (prev[id] ? prev : { ...prev, [id]: true }))
  }

  useEffect(() => {
    if (prevThread.current !== threadId) {
      prevThread.current = threadId
      clearTimers()
      setOutcomes({})
      setDismissed({})
      setErrors({})
      setSecretReceipts([])
      seenPending.current = new Set()
    }
    return clearTimers
  }, [threadId])

  const items = approvalsForThread(list.data ?? [], threadId, sessionIds)
  for (const i of items) if (i.state === 'pending') seenPending.current.add(i.id)
  // An answer given here counts at once: the card is no longer live while the list catches up, so it cannot be tapped twice.
  const pending = items.filter((i) => i.state === 'pending' && !outcomes[i.id])
  const otherPending = otherChatApprovals(list.data ?? []).filter((i) => !outcomes[i.id])
  // One live Allow once per screen: while the pane shows Needs you the thread keeps only stubs, and otherwise only the oldest request is live.
  const pane = usePane(threadId)
  const paneOpen = paneShowsRequests(pane)
  const { live, stubs: waitingStubs } = liveAndStubs(pending, paneOpen)
  const hasSandboxGrant = pending.some(isSandboxGrantNotification) || otherPending.some(isSandboxGrantNotification)
  const grants = useQuery({
    queryKey: SANDBOX_GRANTS_QUERY_KEY,
    queryFn: () => listSandboxGrants(),
    enabled: hasSandboxGrant,
    retry: false,
  })
  const starters = useQuery({
    queryKey: SANDBOX_STARTERS_QUERY_KEY,
    queryFn: listSandboxStarters,
    enabled: hasSandboxGrant,
    retry: false,
  })
  const resolved = items.filter((i) => outcomes[i.id] && !dismissed[i.id]).slice(-RESOLVED_SHOWN)
  const answered = items.filter((i) => (i.state !== 'pending' || outcomes[i.id]) && seenPending.current.has(i.id)).length
  const canKeepGoing = pending.length === 0 && waiting && answered !== 0
  const showSummary = answered !== 0 && !waiting && resolved.length > 0

  const recordOutcome = (id: string, outcome: 'approved' | 'denied') => {
    setOutcomes((prev) => ({ ...prev, [id]: outcome }))
    const existing = timersRef.current.get(id)
    if (existing !== undefined) clearTimeout(existing)
    timersRef.current.set(
      id,
      setTimeout(() => dismissResolved(id), RESOLVED_DISMISS_MS),
    )
  }

  const takeBackOutcome = (id: string) => {
    setOutcomes((prev) => {
      const { [id]: _gone, ...rest } = prev
      return rest
    })
    const timer = timersRef.current.get(id)
    if (timer !== undefined) clearTimeout(timer)
    timersRef.current.delete(id)
  }

  const answer = async (item: NotificationItem, action: ApprovalAction, opts?: { starter?: string }) => {
    setBusy(item.id)
    setErrors((prev) => ({ ...prev, [item.id]: null }))
    // The receipt shows at the tap, before the server has answered; a refusal takes it back.
    recordOutcome(item.id, action === 'reject' || action === 'dismiss' || action === 'stop_helper' ? 'denied' : 'approved')
    try {
      await executeNotificationAction(item.id, action, opts)
    } catch (err) {
      takeBackOutcome(item.id)
      if (!(err instanceof HqHttpError && err.status === HTTP_CONFLICT)) {
        const msg = err instanceof Error ? err.message : t('notice_action_try_again')
        setErrors((prev) => ({ ...prev, [item.id]: msg }))
        toastAlert(msg)
      }
    } finally {
      setBusy(null)
      await client.invalidateQueries({ queryKey: key })
      if (isSandboxGrantNotification(item)) {
        await client.invalidateQueries({ queryKey: SANDBOX_GRANTS_QUERY_KEY })
        await client.invalidateQueries({ queryKey: SANDBOX_RULES_QUERY_KEY })
        await client.invalidateQueries({ queryKey: SANDBOX_SUMMARY_QUERY_KEY })
      }
    }
  }

  const onDialogAnswered = (id: string, choice: 'approve' | 'decline') => {
    recordOutcome(id, choice === 'approve' ? 'approved' : 'denied')
    void client.invalidateQueries({ queryKey: key })
  }
  // A question HQ asked is not an approval: no "Approved" receipt, the card says what was chosen.
  const onAskAnswered = () => void client.invalidateQueries({ queryKey: key })

  const resolvedSecretIds = new Set(secretReceipts.map((r) => r.request_id))
  const threadSecrets = (pendingSecretsQuery.data ?? []).filter(
    (req) =>
      !resolvedSecretIds.has(req.request_id) &&
      (!req.thread_id || req.thread_id === threadId),
  )

  const handleSecretResolved = (res: SecretResolution) => {
    setSecretReceipts((prev) =>
      prev.some((r) => r.request_id === res.request_id) ? prev : [...prev, res],
    )
    void client.invalidateQueries({ queryKey: PENDING_SECRETS_QUERY_KEY })
    void client.invalidateQueries({ queryKey: key })
  }

  if (
    !threadId ||
    (pending.length === 0 &&
      otherPending.length === 0 &&
      resolved.length === 0 &&
      threadSecrets.length === 0 &&
      secretReceipts.length === 0 &&
      !waiting)
  ) {
    return otherwise ? <div className="hq-slot">{otherwise}</div> : null
  }
  return (
    <div className="hq-slot max-h-[45dvh] overflow-y-auto overscroll-contain">
      <div className="max-w-[728px] mx-auto space-y-2">
        {resolved.map((item) => (
          <section key={item.id} className="a-card" data-testid="approval-resolved" aria-label={item.title}>
            <div className="flex items-center justify-between gap-2">
              <p className="text-xs min-w-0">
                <b>{item.title}</b> ·{' '}
                {t(outcomes[item.id] === 'approved' ? 'chat_approval_approved' : 'chat_approval_denied')}
              </p>
              <button
                type="button"
                className="a-btn quiet compact"
                aria-label={t('chat_approval_dismiss', { title: item.title })}
                onClick={() => dismissResolved(item.id)}
              >
                <X className="a-ic sm" aria-hidden="true" />
              </button>
            </div>
          </section>
        ))}
        {secretReceipts.map((res) => (
          <section
            key={res.request_id}
            className="a-card"
            data-testid="secret-request-receipt"
            aria-label={t('secret_receipt_label')}
          >
            <p className="text-xs break-words">{secretReceiptText(res)}</p>
          </section>
        ))}
        {threadSecrets.map((req) => (
          <SecretRequestCard
            key={req.request_id}
            request={req}
            onResolved={handleSecretResolved}
          />
        ))}
        {live.map((item) => (
          <ApprovalEntry
            key={item.id}
            item={item}
            threadId={threadId}
            grants={grants.data?.grants}
            starters={starters.data?.starters}
            busy={busy === item.id}
            error={errors[item.id] ?? null}
            onAnswer={(a, opts) => void answer(item, a, opts)}
            onDialogAnswered={onDialogAnswered}
            onAskAnswered={onAskAnswered}
            reviewedThrough={reviewedThrough}
            streaming={isStreaming}
            onReviewed={() => void client.invalidateQueries({ queryKey: key })}
            onRefreshThread={onRefreshThread}
          />
        ))}
        {waitingStubs.map((item) => (
          <button
            key={item.id}
            type="button"
            className="hq-stub"
            aria-label={t('chat_stub_open', { title: item.title })}
            onClick={() => threadId && useWorkPane.getState().showTab(threadId, 'needs')}
          >
            <span className="a-dot warn" aria-hidden="true" />
            <span className="hq-stub-main">
              <b>{item.title}</b>
              <span className="a-body-sm a-muted">{t('chat_stub_waiting')}</span>
            </span>
            <ChevronRight className="a-ic sm a-muted" aria-hidden="true" />
          </button>
        ))}
        {otherPending.length > 0 && (
          <>
            <p className="text-xs a-muted px-1 pt-1" data-testid="chat-other-approvals-header">
              {t('chat_approval_other_header')}
            </p>
            {paneOpen
              ? otherPending.map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    className="hq-stub"
                    aria-label={t('chat_stub_open', { title: item.title })}
                    onClick={() => threadId && useWorkPane.getState().showTab(threadId, 'needs')}
                  >
                    <span className="a-dot warn" aria-hidden="true" />
                    <span className="hq-stub-main">
                      <b>{item.title}</b>
                      <span className="a-body-sm a-muted">{t('chat_stub_waiting')}</span>
                    </span>
                    <ChevronRight className="a-ic sm a-muted" aria-hidden="true" />
                  </button>
                ))
              : otherPending.map((item) => (
                  <ApprovalEntry
                    key={item.id}
                    item={item}
                    threadId={threadId}
                    canReview={false}
                    grants={grants.data?.grants}
                    starters={starters.data?.starters}
                    busy={busy === item.id}
                    error={errors[item.id] ?? null}
                    onAnswer={(a, opts) => void answer(item, a, opts)}
                    onDialogAnswered={onDialogAnswered}
                    onAskAnswered={onAskAnswered}
                    onReviewed={() => void client.invalidateQueries({ queryKey: key })}
                  />
                ))}
          </>
        )}
        {pending.length === 0 && waiting && answered === 0 && (
          <section className="a-card" aria-label={t('chat_approval_head')}>
            <p className="text-xs font-semibold">{t('chat_approval_head')}</p>
            <p className="text-xs" style={{ color: 'var(--warn)' }}>{t('chat_approval_state')}</p>
          </section>
        )}
        {canKeepGoing && (
          <section className="a-card" aria-label={t('chat_approval_head')}>
            <p className="text-xs">{t('chat_approval_stopped')}</p>
            <div className="a-dlg-actions">
              <button type="button" className="a-btn" onClick={onKeepGoing}>
                {t('chat_keep_going')}
              </button>
            </div>
          </section>
        )}
        {showSummary && <p className="text-xs a-muted px-1">{tn('chat_approval_summary', answered)}</p>}
      </div>
    </div>
  )
}

interface EntryProps {
  item: NotificationItem
  threadId: string
  /** False for a card from no chat: this chat's replies are not what it read, so "I checked this" would clear the wrong thing. */
  canReview?: boolean
  grants?: SandboxGrant[]
  starters?: SandboxGrantProfile[]
  busy: boolean
  error?: string | null
  onAnswer: (action: ApprovalAction, opts?: { starter?: string }) => void
  onDialogAnswered: (id: string, choice: 'approve' | 'decline') => void
  onAskAnswered?: () => void
  reviewedThrough?: string
  streaming?: boolean
  onReviewed: () => void
  onRefreshThread?: ThreadRefresh
}

function ApprovalEntry({ item, threadId, canReview = true, grants, starters, busy, error, onAnswer, onDialogAnswered, onAskAnswered, reviewedThrough, streaming = false, onReviewed, onRefreshThread }: EntryProps) {
  const ask = openAsk(item)
  if (ask) {
    return (
      <div>
        <p className="text-xs font-semibold px-1 pb-1">
          {item.title} · <span style={{ color: 'var(--warn)' }}>{t('chat_approval_state')}</span>
        </p>
        <AskAnswer notification={item} ask={ask} onAnswered={() => onAskAnswered?.()} onDismiss={() => onAnswer('dismiss')} />
      </div>
    )
  }
  const dialog = openDialog(item)
  if (dialog) {
    return (
      <div>
        <p className="text-xs font-semibold px-1 pb-1">
          {item.title} · <span style={{ color: 'var(--warn)' }}>{t('chat_approval_state')}</span>
        </p>
        <DialogAnswer notification={item} dialog={dialog} onAnswered={onDialogAnswered} />
      </div>
    )
  }
  if (isSandboxGrantNotification(item)) {
    const parsed = parseSandboxGrantNotification(item, grants)
    return (
      <div>
        <p className="text-xs font-semibold px-1 pb-1">
          {t('chat_approval_head')} · <span style={{ color: 'var(--warn)' }}>{t('chat_approval_state')}</span>
        </p>
        <SandboxGrantCard
          grant={parsed}
          starters={starters}
          busy={busy}
          error={error}
          onAnswer={(ans) =>
            onAnswer(ans.action, ans.action === 'allow_starter' ? { starter: ans.starter } : undefined)
          }
        />
      </div>
    )
  }
  // A helper stopped at its limits is resumed or stopped by name; "Decline" here would stop it unasked.
  if (item.waiting?.kind === 'paused_helper') {
    return (
      <section className="a-card" aria-label={item.title}>
        <p className="text-xs font-semibold">{item.title}</p>
        <p className="text-xs">{item.description}</p>
        <WaitingButtons
          buttons={item.waiting.buttons}
          disabled={busy}
          onCall={(call) => call.type === 'action' && onAnswer(call.action as ApprovalAction)}
        />
        {error && <p role="alert">{error}</p>}
      </section>
    )
  }
  const signOff = signOffKind(item)
  if (signOff) {
    return (
      <section className="a-card" aria-label={item.title}>
        <p className="text-xs font-semibold">{item.title}</p>
        <p className="text-xs">{item.description}</p>
        <SignOffActions notification={item} kind={signOff} busy={busy} onAction={(a) => onAnswer(a as ApprovalAction)} />
        {error && <p role="alert">{error}</p>}
      </section>
    )
  }
  const { said, rest } = splitSaid(item.description)
  const words = said?.replace(/^You said:\s*/, '').replace(/^[“"]|[”"]$/g, '') ?? null
  const site = item.metadata.approval?.site
  const folder = item.metadata.approval?.folder
  const pattern = item.metadata.approval?.pattern
  const rule = item.metadata.approval?.rule
  const tainted = item.metadata.approval?.tainted
  const requests = item.metadata.approval?.recent_requests ?? 0
  const nudge = requests >= (item.metadata.approval?.nudge_at ?? Number.POSITIVE_INFINITY)
  return (
    <div>
      <p className="text-xs font-semibold px-1 pb-1">
        {item.metadata.approval && canReview ? t('chat_approval_head') : item.title} · <span style={{ color: 'var(--warn)' }}>{t('chat_approval_state')}</span>
      </p>
      {said && (
        <p className="text-xs" data-testid="approval-said">
          {t('chat_approval_you_said', { words: words ?? '' })} · {clockTime(Date.parse(item.created_at))}
        </p>
      )}
      <ApprovalCard
        title={item.title}
        quoteTitle={t('approval_quote_chat')}
        summary={item.metadata.approval?.summary}
        message={item.waiting?.quote}
        runs={runsSomething(item)}
        tool={item.metadata.approval?.tool}
        args={item.metadata.approval?.args}
        inWords={item.metadata.approval?.words ?? (rest || item.description)}
        loses={item.metadata.approval?.loses}
        verb={item.metadata.approval?.verb}
        tainted={tainted}
        requireDetailsFirst={mustReadFirst(item)}
        readReason={item.metadata.approval?.read_first}
        busy={busy}
        error={error}
        onDecline={() => onAnswer('reject')}
        onAllow={() => onAnswer('approve')}
        alsoAllow={
          <>
            {tainted === true && canReview && !streaming && reviewedThrough && (
              <ReviewedSafeButton
                threadId={threadId}
                through={reviewedThrough}
                streaming={streaming}
                onReviewed={onReviewed}
                onRefresh={onRefreshThread}
              />
            )}
            {site && (
              <button type="button" className="a-btn secondary" disabled={busy} onClick={() => onAnswer('approve_site')}>
                {t('approval_allow_site', { site })}
              </button>
            )}
            {folder && (
              <button
                type="button"
                className="a-btn secondary"
                disabled={busy}
                title={t('approval_folder_note')}
                onClick={() => onAnswer('approve_folder')}
              >
                {t('approval_allow_folder', { folder })}
              </button>
            )}
            {pattern && (
              <button
                type="button"
                className="a-btn secondary"
                disabled={busy}
                title={t(pattern.runs_code ? 'approval_pattern_note_code' : 'approval_pattern_note')}
                onClick={() => onAnswer('approve_pattern')}
              >
                {t('approval_allow_pattern', { kind: pattern.label })}
              </button>
            )}
            {rule && (
              <button
                type="button"
                className="a-btn secondary"
                disabled={busy}
                title={t('approval_rule_note')}
                onClick={() => onAnswer('approve_rule')}
              >
                {t('approval_allow_rule', { what: rule.what ?? `pushing ${rule.destination}` })}
              </button>
            )}
          </>
        }
      />
      {nudge && (
        <p className="text-xs a-muted px-1 pt-1" data-testid="approval-nudge">
          {t('approval_nudge', { n: requests })}{' '}
          <a href="/helpers" className="a-link">
            {t('approval_nudge_helpers')}
          </a>
        </p>
      )}
    </div>
  )
}
