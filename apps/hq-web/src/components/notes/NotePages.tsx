import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { hqFetch } from '~/lib/hqAuth'
import { fetchNotePages, notePageUrl } from '~/lib/suiteApi'
import { ModelTurn } from './ModelTurn'
import { t } from '~/strings'
import '~/components/vault/notes.css'

/** One page's picture. The request carries the sign-in header, so the bytes come through a blob. */
function PageImage({ path, n, total }: { path: string; n: number; total: number }) {
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let made: string | null = null
    let live = true
    setUrl(null)
    setFailed(false)
    hqFetch(notePageUrl(path, n))
      .then((res) => (res.ok ? res.blob() : Promise.reject(new Error(String(res.status)))))
      .then((blob) => {
        if (!live) return
        made = URL.createObjectURL(blob)
        setUrl(made)
      })
      .catch(() => live && setFailed(true))
    return () => {
      live = false
      if (made) URL.revokeObjectURL(made)
    }
  }, [path, n])
  const word = failed ? 'failed' : url ? 'ready' : 'waiting'
  const shown = {
    failed: <p className="a-body-sm a-muted">{t('pages_failed')}</p>,
    waiting: <span role="status" className="a-skel t" aria-label={t('pages_loading')} />,
    ready: <img className="an-page" src={url ?? undefined} alt={t('pages_alt', { n, total })} />,
  }
  return shown[word]
}

/** A page holding a 3D model: its four views, and a button that lets the owner turn it. */
function ModelPage({ path, n, total }: { path: string; n: number; total: number }) {
  const [turning, setTurning] = useState(false)
  return (
    <div>
      <button type="button" className="a-btn secondary compact" aria-pressed={turning} onClick={() => setTurning(!turning)}>
        {turning ? t('pages_turn_stop') : t('pages_turn')}
      </button>
      {turning ? <ModelTurn path={path} n={n} /> : <PageImage path={path} n={n} total={total} />}
    </div>
  )
}

/**
 * The note as pages: what a deck, document or sheet looks like when it is printed or sent, drawn by
 * hq itself. Closed until asked for, so a note opens as fast as before and no page is drawn unseen.
 */
export function NotePages({ path }: { path: string }) {
  const [open, setOpen] = useState(false)
  const info = useQuery({ queryKey: ['note-pages', path], queryFn: () => fetchNotePages(path), enabled: open, staleTime: 30_000, retry: false })
  return (
    <section className="an-pages">
      <button type="button" className="a-btn secondary compact" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? t('pages_hide') : t('pages_see')}
      </button>
      {open && info.isPending && <span role="status" className="a-skel t" aria-label={t('pages_loading')} />}
      {open && info.isError && <p className="a-body-sm a-muted">{t('pages_failed')}</p>}
      {open && info.data && (
        <>
          {info.data.kind !== 'canvas' && <p className="a-body-sm a-muted">{t('pages_caption')}</p>}
          {info.data.warnings.map((w) => (
            <p key={w} className="a-body-sm a-muted">
              {w}
            </p>
          ))}
          <div className="an-pages-list">
            {Array.from({ length: info.data.shown }, (_, i) => {
              const Page = info.data.models?.includes(i + 1) ? ModelPage : PageImage
              return <Page key={i + 1} path={path} n={i + 1} total={info.data.pages} />
            })}
          </div>
        </>
      )}
    </section>
  )
}
