import { useState, type ReactNode } from 'react'
import { Download } from 'lucide-react'
import { t } from '~/strings'
import type { RequestMail, RequestView } from '~/lib/notificationsApi'
import { toastNotice } from '~/lib/toast'
import { downloadVaultFile } from '~/lib/vaultApi'

/** A message or a value longer than this is cut on a closed card. */
const CLIP_CHARS = 700
const CLIP_LINES = 12

export function isLong(text: string): boolean {
  return text.length > CLIP_CHARS || text.split('\n').length > CLIP_LINES
}

function clip(text: string): string {
  return `${text.split('\n').slice(0, CLIP_LINES).join('\n').slice(0, CLIP_CHARS).trimEnd()}…`
}

/** Whether a closed card leaves out part of the request. Recipients are never left out. */
export function requestIsCut(view: RequestView): boolean {
  if (view.mail) return isLong(view.mail.body) || view.mail.also.some((r) => isLong(r.value))
  return [...(view.rows ?? []).map((r) => r.value), ...(view.notes ?? [])].some(isLong)
}

function Line({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div>
      <dt className="text-xs a-muted">{label}</dt>
      <dd className="a-body-sm whitespace-pre-wrap break-words">{children}</dd>
    </div>
  )
}

function recipients(mail: RequestMail): ReactNode {
  if (mail.to.length) return mail.to.join('\n')
  if (mail.kind === 'reply') return t('request_to_sender')
  return t('request_no_recipient')
}

function original(mail: RequestMail): string | null {
  const o = mail.original
  if (!o) return null
  if (!o.subject && !o.from) return t('request_original_unseen')
  return t('request_original', { subject: o.subject ?? t('request_no_subject'), from: o.from ?? '?' })
}

function AttachedFile({ name, path }: { name: string; path?: string }) {
  if (!path) return <p className="a-body-sm break-words">{name}</p>
  const open = () => downloadVaultFile(path, name).catch(() => toastNotice(t('chat_file_link_missing')))
  return (
    <button type="button" className="a-btn secondary compact" onClick={open}>
      <Download className="a-ic sm" aria-hidden="true" />
      {t('request_open_file', { name })}
    </button>
  )
}

/** The request as it will go: who gets it, what it says, what is attached. `full` shows every word. */
export function RequestBody({ view, full }: { view: RequestView; full: boolean }) {
  const mail = view.mail
  const show = (text: string) => (full || !isLong(text) ? text : clip(text))
  const files = view.files ?? []
  // A file HQ lists itself is not listed twice.
  const held = (mail?.attachments ?? []).filter((name) => !files.some((f) => f.name === name || f.path === name))
  const about = mail ? original(mail) : null
  return (
    <div className="hq-request" data-testid="request">
      <dl className="hq-approval-summary">
        {mail && (
          <>
            {about && <Line label={t(mail.kind === 'forward' ? 'request_forwarding' : 'request_reply_to')}>{about}</Line>}
            {mail.from && <Line label={t('request_from')}>{mail.from}</Line>}
            <Line label={t('request_to')}>{recipients(mail)}</Line>
            {mail.cc.length > 0 && <Line label={t('request_cc')}>{mail.cc.join('\n')}</Line>}
            {mail.bcc.length > 0 && <Line label={t('request_bcc')}>{mail.bcc.join('\n')}</Line>}
            {/* A reply or a forward keeps the earlier subject when it names none. */}
            {(mail.subject || !mail.original) && <Line label={t('request_subject')}>{mail.subject || t('request_no_subject')}</Line>}
            {mail.send_at && <Line label={t('request_send_at')}>{mail.send_at}</Line>}
            {mail.also.map((row) => (
              <Line key={row.label} label={row.label}>
                {show(row.value)}
              </Line>
            ))}
          </>
        )}
        {(view.rows ?? []).map((row) => (
          <Line key={row.label} label={row.label}>
            {show(row.value)}
          </Line>
        ))}
      </dl>
      {(held.length > 0 || files.length > 0) && (
        <div className="hq-request-files" data-testid="request-files">
          <p className="text-xs a-muted">{t('request_attached')}</p>
          {files.map((file, i) => (
            <AttachedFile key={`${file.name}-${i}`} name={file.name} path={file.path} />
          ))}
          {held.map((name, i) => (
            <p key={`${name}-${i}`} className="a-body-sm break-words">
              {name}
            </p>
          ))}
          {held.length > 0 && <p className="text-xs a-muted">{t('request_attached_unseen')}</p>}
        </div>
      )}
      {mail && (
        <>
          <blockquote className="hq-request-message" data-testid="request-message">
            {mail.body ? show(mail.body) : <span className="a-muted">{t('request_empty')}</span>}
          </blockquote>
          {mail.quotes_original && <p className="text-xs a-muted">{t('request_quotes_original')}</p>}
          {mail.adds_signature && <p className="text-xs a-muted">{t('request_signature')}</p>}
          {mail.formatted && <p className="text-xs a-muted">{t('request_formatted')}</p>}
        </>
      )}
      {(view.notes ?? []).map((note, i) => (
        <p key={i} className="text-xs whitespace-pre-wrap break-words">
          {show(note)}
        </p>
      ))}
      {view.why && (
        <div data-testid="request-why">
          <p className="text-xs a-muted">{t('request_why', { who: view.who ?? '' })}</p>
          <p className="a-body-sm whitespace-pre-wrap break-words">{view.why}</p>
        </div>
      )}
    </div>
  )
}

/** The request in full, with HQ's exact words for it underneath. */
export function RequestDetail({ view, exact }: { view: RequestView; exact: string }) {
  return (
    <>
      <RequestBody view={view} full />
      <details className="hq-approval-call" data-testid="approval-raw">
        <summary>{t('approval_show_call')}</summary>
        <pre className="a-quote">{exact}</pre>
      </details>
    </>
  )
}

/** A no that says why, for the connection that asked to read. */
export function DeclineWithReason({ who, busy, onSend }: { who: string; busy: boolean; onSend: (note: string) => void }) {
  const [open, setOpen] = useState(false)
  const [note, setNote] = useState('')
  if (!open) {
    return (
      <button type="button" className="a-btn quiet compact" data-testid="decline-why" disabled={busy} onClick={() => setOpen(true)}>
        {t('request_decline_why')}
      </button>
    )
  }
  const send = () => {
    if (note.trim()) onSend(note.trim())
  }
  return (
    <form
      className="hq-request-decline"
      onSubmit={(e) => {
        e.preventDefault()
        send()
      }}
    >
      <input
        className="a-input"
        autoFocus
        maxLength={500}
        value={note}
        aria-label={t('request_decline_note', { who })}
        placeholder={t('request_decline_note', { who })}
        onChange={(e) => setNote(e.target.value)}
      />
      <button type="submit" className="a-btn safe compact" disabled={busy || !note.trim()}>
        {t('request_decline_send')}
      </button>
    </form>
  )
}
