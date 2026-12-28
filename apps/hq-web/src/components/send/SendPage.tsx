import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { SENT_KEY, copyOnThisDevice, fetchSent, removeAllSent, removeSent, sendText, type SentText } from '~/lib/sentApi'
import { clockTime, dayAndTime, daysAgo } from '~/lib/time'
import { toastAlert, toastNotice } from '~/lib/toast'
import { t } from '~/strings'

const POLL_MS = 5_000

const reasonOf = (e: unknown) => t('send_failed', { reason: (e as { message?: string } | null)?.message ?? '' })

/** The time alone for today, with the day for later. */
const until = (ms: number) => (daysAgo(ms) === 0 ? clockTime(ms) : dayAndTime(ms))

/** The Send page: put text here on one device, copy it on another. */
export function SendPage() {
  const [text, setText] = useState('')
  const [secret, setSecret] = useState(false)
  const client = useQueryClient()
  // Always asked again: what was waiting a moment ago may have been removed, and it is never saved.
  const list = useQuery({ queryKey: SENT_KEY, queryFn: fetchSent, refetchInterval: POLL_MS, gcTime: 0 })
  const refresh = () => client.invalidateQueries({ queryKey: SENT_KEY })
  const send = useMutation({
    mutationFn: () => sendText(text, secret),
    onSuccess: () => {
      setText('')
      setSecret(false)
      return refresh()
    },
    onError: (e) => toastAlert(reasonOf(e)),
  })
  const clear = useMutation({ mutationFn: removeAllSent, onSettled: refresh, onError: (e) => toastAlert(reasonOf(e)) })
  const items = list.data?.items ?? []

  return (
    <Panes
      detail={
        <>
          <PaneHead title={t('send_title')}>
            {items.length > 1 && (
              <button type="button" className="a-btn compact quiet" disabled={clear.isPending} onClick={() => clear.mutate()}>
                {t('send_remove_all')}
              </button>
            )}
          </PaneHead>
          <div className="hq-inbox-body">
            <div className="a-wrap flex flex-col gap-4 py-4">
              {list.data?.hidden && (
                <p role="status" className="a-body-sm">
                  {t('send_hidden')}
                </p>
              )}
              {list.data?.shut && (
                <p role="status" className="a-body-sm">
                  {t('send_shut')}
                </p>
              )}
              <form
                className="flex flex-col gap-3"
                onSubmit={(e) => {
                  e.preventDefault()
                  send.mutate()
                }}
              >
                <label className="a-field">
                  <span className="a-field-label">{t('send_box_label')}</span>
                  <textarea
                    className="a-input"
                    rows={4}
                    value={text}
                    placeholder={t('send_box_placeholder')}
                    autoComplete="off"
                    autoCorrect="off"
                    autoCapitalize="off"
                    spellCheck={false}
                    onChange={(e) => setText(e.target.value)}
                  />
                </label>
                <label className="flex items-center gap-2 a-body-sm min-h-11">
                  <input type="checkbox" checked={secret} onChange={(e) => setSecret(e.target.checked)} />
                  <span>{t('send_secret')}</span>
                </label>
                <button type="submit" className="a-btn block" disabled={send.isPending || !text.trim() || list.data?.shut}>
                  {t(send.isPending ? 'send_sending' : 'send_button')}
                </button>
              </form>
              {list.isError && <LoadFailed text={t('send_load_failed')} onRetry={() => void list.refetch()} />}
              {list.data && items.length === 0 && <p className="a-body-sm a-muted">{t('send_empty')}</p>}
              {!list.data?.hidden && items.map((item) => (
                <SentCard key={item.id} item={item} onGone={refresh} />
              ))}
            </div>
          </div>
        </>
      }
    />
  )
}

export function SentCard({ item, onGone }: { item: SentText; onGone: () => unknown }) {
  const [shown, setShown] = useState(!item.secret)
  const [copied, setCopied] = useState(false)
  const remove = useMutation({ mutationFn: () => removeSent(item.id), onSettled: onGone, onError: (e) => toastAlert(reasonOf(e)) })
  const lines = item.text.split('\n').length
  const copy = () =>
    void copyOnThisDevice(item.text, item.secret).then((ok) => {
      setCopied(ok)
      if (ok) toastNotice(t('send_copied'))
      else {
        // Nothing can be written from here, so the words are put where they can be selected.
        setShown(true)
        toastAlert(t('send_copy_failed'))
      }
    })

  return (
    <div className="a-card" data-testid="sent-row">
      <span className="a-cap a-muted">{t('send_from', { from: item.from, time: until(item.until * 1000) })}</span>
      {shown ? (
        <pre className="whitespace-pre-wrap break-all max-h-60 overflow-auto select-text" style={{ fontFamily: 'var(--font-mono)' }}>
          {item.text}
        </pre>
      ) : (
        <p className="a-body-sm a-muted">{t('send_covered')}</p>
      )}
      {lines > 1 && <span className="a-cap a-muted">{t('send_lines', { n: lines })}</span>}
      <div className="a-card-actions">
        <button type="button" className="a-btn compact" onClick={copy}>
          {t(copied ? 'send_copied' : 'send_copy')}
        </button>
        {item.secret && (
          <button type="button" className="a-btn compact secondary" onClick={() => setShown((v) => !v)}>
            {t(shown ? 'send_cover' : 'send_show')}
          </button>
        )}
        <button type="button" className="a-btn compact quiet" disabled={remove.isPending} onClick={() => remove.mutate()}>
          {t('send_remove')}
        </button>
      </div>
    </div>
  )
}
