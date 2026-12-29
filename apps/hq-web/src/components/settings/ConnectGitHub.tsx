import { useId, useState, type FormEvent } from 'react'
import { Sheet } from '~/components/ui/Sheet'
import type { BeginGitHub, LockboxCaller } from '~/lib/lockboxApi'
import { chosenFrom } from '~/lib/lockboxLevels'
import { t } from '~/strings'
import { LockboxPick, type Picks } from './LockboxPick'

/** Connecting GitHub. There is nothing to type: GitHub's own pages open in a tab and come back to HQ. */
export function ConnectGitHub({ again, callers, busy, error, onBegin, onClose }: {
  /** The sign-in to renew; empty for a new one. */
  again: string
  callers: LockboxCaller[]
  busy: boolean
  error: string | null
  onBegin: BeginGitHub
  onClose: () => void
}) {
  const [picks, setPicks] = useState<Picks>({})
  const [url, setUrl] = useState<string | null>(null)
  const id = useId()

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (busy) return
    const to = await onBegin(again, again === '' ? chosenFrom(callers, picks, false) : [])
    if (to === null) return
    setUrl(to)
    window.open(to, '_blank', 'noopener,noreferrer')
  }

  return (
    <Sheet
      title={t('lockbox_pick_github')}
      placement="side"
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="a-btn secondary" disabled={busy} onClick={onClose}>
            {t('spend_cancel')}
          </button>
          {url === null && (
            <button type="submit" form={id} className="a-btn" disabled={busy}>
              {t('lockbox_github_go')}
            </button>
          )}
        </>
      }
    >
      <form id={id} onSubmit={(e) => void submit(e)} className="flex flex-col gap-3">
        {url === null ? (
          <>
            <p className="a-muted">{t('lockbox_github_body')}</p>
            {again === '' && <LockboxPick callers={callers} picks={picks} disabled={busy} onPick={setPicks} />}
          </>
        ) : (
          <>
            <p className="a-body-sm">{t('lockbox_github_waiting')}</p>
            <a className="a-btn secondary self-start" href={url} target="_blank" rel="noopener noreferrer">{t('lockbox_github_go')}</a>
          </>
        )}
        {error && <p role="alert" className="a-warn-t a-body-sm">{error}</p>}
      </form>
    </Sheet>
  )
}
