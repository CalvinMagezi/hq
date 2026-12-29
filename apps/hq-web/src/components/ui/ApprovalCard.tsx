import { useState, type KeyboardEvent, type ReactNode } from 'react'
import { t } from '~/strings'
import type { WaitingQuote } from '~/lib/waiting'
import type { ApprovalSummaryRow, RequestView } from '~/lib/notificationsApi'
import { RequestBody, requestIsCut } from './RequestBody'
import { isMacPlatform } from '~/lib/keyWords'

const QUOTE_LIMIT = 600
/** Facts shown on a closed card; the rest wait behind Details. */
export const COLLAPSED_ROWS = 3
const FORM_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT'])

export interface ApprovalKeyInput {
  key: string
  metaKey?: boolean
  ctrlKey?: boolean
  altKey?: boolean
  shiftKey?: boolean
  isComposing?: boolean
  targetTag?: string
  targetIsContentEditable?: boolean
  targetHandlesOwnEnter?: boolean
}

export type ApprovalKeyOutcome = 'decline' | 'allow' | 'ignore'

/** Small key label shown on risky allow buttons. */
export function allowKeyHint(mac: boolean = isMacPlatform()): string {
  return t(mac ? 'approval_kbd_allow_mac' : 'approval_kbd_allow_other')
}

/** Enter on a focused approval card takes only the safe answer; Cmd/Ctrl+Enter allows. */
export function approvalKeyAction(
  e: ApprovalKeyInput,
  opts: { busy?: boolean; canAllow?: boolean },
): ApprovalKeyOutcome {
  if (opts.busy || e.isComposing || e.key !== 'Enter') return 'ignore'
  if (e.targetIsContentEditable || e.altKey || e.shiftKey) return 'ignore'
  if (e.targetTag && FORM_TAGS.has(e.targetTag.toUpperCase())) return 'ignore'
  if (e.metaKey || e.ctrlKey) return opts.canAllow === false ? 'ignore' : 'allow'
  if (e.targetHandlesOwnEnter) return 'ignore'
  return 'decline'
}

/** Converts a React keyboard event on an approval card into a safe/allow decision. */
export function handleApprovalKeyDown(
  e: KeyboardEvent<HTMLElement>,
  opts: { busy?: boolean; canAllow?: boolean; onDecline: () => void; onAllow: () => void },
): void {
  const target = e.target as HTMLElement | null
  const outcome = approvalKeyAction(
    {
      key: e.key,
      metaKey: e.metaKey,
      ctrlKey: e.ctrlKey,
      altKey: e.altKey,
      shiftKey: e.shiftKey,
      isComposing: e.nativeEvent?.isComposing,
      targetTag: target?.tagName,
      targetIsContentEditable: target?.isContentEditable,
      targetHandlesOwnEnter: Boolean(target?.closest?.('button, summary, a')),
    },
    opts,
  )
  if (outcome === 'ignore') return
  e.preventDefault()
  if (outcome === 'decline') opts.onDecline()
  else opts.onAllow()
}

/** The arguments as one line the owner can read: `{"path": "Projects/Old plan.md"}`. */
export function quoteArgs(args: Record<string, unknown> | null | undefined): string {
  if (!args) return ''
  const parts = Object.entries(args).map(([k, v]) => `${JSON.stringify(k)}: ${JSON.stringify(v)}`)
  return `{${parts.join(', ')}}`
}

/** The label of the Allow button: "Allow once", or "Allow delete" when allowing loses something. */
export function allowLabel(loses: boolean | undefined, verb: string | null | undefined): string {
  return loses && verb ? t('approval_allow_verb', { verb }) : t('notice_action_allow_once')
}

/** A request that loses something never gets the green button. */
export function allowTone(loses: boolean | undefined): 'danger' | 'ask' {
  return loses ? 'danger' : 'ask'
}

export interface ApprovalCardProps {
  /** The request laid out to be read; shown in place of the call, which stays under "Show the exact request". */
  request?: RequestView | null
  /** The card's words as HQ wrote them, when there is no tool call to quote. */
  exact?: string | null
  /** The tool name, when the server recorded a tool call. */
  tool?: string | null
  /** The arguments, or the command text when the request is a shell command. */
  args?: Record<string, unknown> | null
  command?: string | null
  /** The few facts shown in full in place of the raw call, which then sits under Details. */
  summary?: ApprovalSummaryRow[] | null
  /** The message the request would send, as HQ quotes it; shown in place of the call. */
  message?: WaitingQuote | null
  /** What is asked, so two cards on one page have two names for a screen reader. */
  title?: string
  /** False for an ask that runs no tool (an offer, a reminder): its words are the whole of it, so there is nothing to quote. */
  runs?: boolean
  /** What the quote is headed with, for example approval_quote_chat. */
  quoteTitle: string
  /** HQ's own explanation, always below the quote and marked as HQ's words. */
  inWords?: string | null
  loses?: boolean
  verb?: string | null
  /** False when only the agent's own page can answer: no Allow button. */
  canAllow?: boolean
  /** True when the chat had read outside text before asking. */
  tainted?: boolean
  /** True when the owner must open Details before Allow is shown; HQ decides it (`approval.read_first`), the card does not. */
  requireDetailsFirst?: boolean
  /** Why: `outside_text` (the chat read outside text and this loses something) or `long_request` (the facts do not fit the card). */
  readReason?: string | null
  /** The card starts open (a test, or a card the owner came to to read). */
  defaultOpen?: boolean
  /** Other ways to allow this (this folder for the chat, this site, always here): under the open card, never on the closed one. */
  alsoAllow?: ReactNode
  busy?: boolean
  error?: string | null
  onDecline: () => void
  onAllow: () => void
  /** Where the other answers live. */
  more?: ReactNode
}

/** One approval: the message HQ will send (or the exact tool call), HQ's words after, Decline left of Allow. */
export function ApprovalCard(p: ApprovalCardProps) {
  const [open, setOpenRaw] = useState(p.defaultOpen ?? false)
  // Once opened, a card that must be read first stays answerable, even if it is folded again.
  const [seen, setSeen] = useState(p.defaultOpen ?? false)
  const setOpen = (v: boolean) => {
    setOpenRaw(v)
    if (v) setSeen(true)
  }
  const request = p.request ?? null
  const cutRequest = request !== null && requestIsCut(request)
  // What is cut from a closed card is read before it can be allowed.
  const reading = (Boolean(p.requireDetailsFirst) || cutRequest) && !seen
  const allowEnabled = p.canAllow !== false && !reading
  const raw = p.command ?? quoteArgs(p.args)
  const cut = raw.length > QUOTE_LIMIT
  const shown = cut ? raw.slice(0, QUOTE_LIMIT) : raw
  const allow = allowLabel(p.loses, p.verb)
  const allowHint = allowKeyHint()
  // HQ quotes the message when the request is about sending words; the call itself sits under "Show the exact request".
  const message = p.command || p.request ? null : p.message
  const wordsOnly = !p.request && p.runs === false && !p.tool && !raw && Boolean(p.inWords)
  const plain = (text: string) => text.replace(/\s+/g, ' ').trim()
  // Words that only say the quoted command again tell the person nothing new.
  const repeats = raw !== '' && plain(raw).includes(plain(p.inWords ?? ''))
  const quote = (text: string, testId: string, more: boolean) => (
    <blockquote className="a-quote" data-testid={testId}>
      {p.tool && <code data-testid="approval-tool">{p.tool}</code>}
      {text && <pre className="whitespace-pre-wrap break-words">{text}</pre>}
      {!p.tool && !text && <span>{t('approval_not_read')}</span>}
      {more && <small>{t('approval_more')}</small>}
    </blockquote>
  )
  const call = quote(shown, 'approval-quote', cut)
  // The whole call, never cut: what Details opens.
  const details = (
    <details
      className="hq-approval-call"
      data-testid="approval-details"
      open={open}
      onToggle={(e) => {
        setOpen(e.currentTarget.open)
      }}
    >
      <summary>{t('approval_details')}</summary>
      {quote(raw || p.inWords || '', 'approval-full', false)}
    </details>
  )
  const summary = !request && p.summary?.length ? p.summary : null
  const facts = (rows: ApprovalSummaryRow[]) => (
    <dl className="hq-approval-summary" data-testid="approval-summary">
      {rows.map((row) => (
        <div key={row.label}>
          <dt className="text-xs a-muted">{row.label}</dt>
          <dd className="a-body-sm">
            {row.prose ? (
              <span className="whitespace-pre-wrap break-words">{row.value}</span>
            ) : (
              <code className={`whitespace-pre-wrap break-words${row.clip && !open ? ' line-clamp-4' : ''}`}>{row.value}</code>
            )}
          </dd>
        </div>
      ))}
    </dl>
  )
  const hiddenFacts = summary ? Math.max(0, summary.length - COLLAPSED_ROWS) : 0
  return (
    <section
      className="a-card is-approval"
      tabIndex={0}
      aria-label={[t('approval_head', { who: p.request?.who ?? t('approval_who_hq') }), p.title].filter(Boolean).join(': ')}
      onKeyDown={(e) =>
        handleApprovalKeyDown(e, {
          busy: p.busy,
          canAllow: allowEnabled,
          onDecline: p.onDecline,
          onAllow: p.onAllow,
        })
      }
    >
      {message && (
        <>
          <p className="text-xs font-semibold">{t('approval_quote_send')}</p>
          <blockquote className="a-quote" data-testid="approval-message">
            {message.to && <small>{t('approval_quote_to', { to: message.to })}</small>}
            {message.lines.map((line, i) => (
              <p key={i}>{line}</p>
            ))}
            {message.more && <small>{t('approval_more')}</small>}
          </blockquote>
          <details
            className="hq-approval-call"
            data-testid="approval-details"
            open={open}
            onToggle={(e) => {
              setOpen(e.currentTarget.open)
            }}
          >
            <summary>{t('approval_show_call')}</summary>
            {summary && facts(summary)}
            {quote(raw || p.inWords || '', 'approval-full', false)}
          </details>
        </>
      )}
      {request && (
        <>
          <RequestBody view={request} full={open} />
          {open && (
            <details className="hq-approval-call" data-testid="approval-details">
              <summary>{t('approval_show_call')}</summary>
              {quote(raw || p.exact || p.inWords || '', 'approval-full', false)}
            </details>
          )}
        </>
      )}
      {!message && summary && (
        <>
          <p className="text-xs font-semibold">{p.quoteTitle}</p>
          {facts(open ? summary : summary.slice(0, COLLAPSED_ROWS))}
          {!open && hiddenFacts > 0 && (
            <p className="text-xs a-muted" data-testid="approval-more-facts">
              {t('approval_more_facts', { n: hiddenFacts })}
            </p>
          )}
          {open && (
            <details className="hq-approval-call" data-testid="approval-details">
              <summary>{t('approval_show_call')}</summary>
              {quote(raw || p.inWords || '', 'approval-full', false)}
            </details>
          )}
        </>
      )}
      {wordsOnly && <p className="a-body-sm">{p.inWords}</p>}
      {!request && !message && !summary && !wordsOnly && (
        <>
          <p className="text-xs font-semibold">{p.quoteTitle}</p>
          {call}
          {(cut || p.requireDetailsFirst) && details}
        </>
      )}
      {p.tainted && (
        <p className="text-xs a-warn-t" data-testid="approval-tainted-note">
          {t('approval_tainted_note')}
        </p>
      )}
      {reading && p.readReason && (
        <p className="text-xs a-warn-t" data-testid="approval-read-first">
          {t(p.readReason === 'outside_text' ? 'approval_read_outside' : 'approval_read_long')}
        </p>
      )}
      {!request && p.inWords && !wordsOnly && !repeats && (!summary || open) && (
        <>
          <p className="text-xs font-semibold">{t('approval_in_words')}</p>
          <p className="text-xs">{p.inWords}</p>
        </>
      )}
      <div className="a-card-actions">
        <button type="button" className="a-btn safe" disabled={p.busy} onClick={p.onDecline}>
          {t('notice_action_decline')}
          <kbd className="a-kbd" aria-hidden="true">
            {t('approval_kbd_safe')}
          </kbd>
        </button>
        {allowEnabled && (
          <button
            type="button"
            // Safe answer is neutral-filled; allowing stays outlined or red when destructive.
            className={allowTone(p.loses) === 'danger' ? 'a-btn danger' : 'a-btn secondary'}
            disabled={p.busy}
            aria-busy={p.busy || undefined}
            onClick={p.onAllow}
          >
            {p.busy ? t('approval_answering') : allow}
            {!p.busy && (
              <kbd className="a-kbd" aria-hidden="true">
                {allowHint}
              </kbd>
            )}
          </button>
        )}
        {reading && p.canAllow !== false && (
          <button type="button" className="a-btn secondary" disabled={p.busy} data-testid="approval-review" onClick={() => setOpen(true)}>
            {t('approval_review_allow')}
          </button>
        )}
        {(summary || request) && (
          <button type="button" className="a-btn quiet compact" aria-expanded={open} data-testid="approval-toggle" onClick={() => setOpen(!open)}>
            {open ? t(request ? 'request_show_less' : 'approval_hide') : t(cutRequest ? 'request_read_all' : 'approval_details')}
          </button>
        )}
        {p.more}
      </div>
      {open && p.alsoAllow && (
        <div className="a-btns" data-testid="approval-also-allow">
          {p.alsoAllow}
        </div>
      )}
      {p.error && <p role="alert">{p.error}</p>}
    </section>
  )
}
