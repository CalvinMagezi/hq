// While HQ or an agent is using a screen, a card opens on whatever page the owner is on: the live picture, what is being
// done in words, where the last click landed, and Stop. It goes away when the screen has been left alone for a while.
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useNavigate, useRouterState } from '@tanstack/react-router'
import { Eye, EyeOff } from 'lucide-react'
import { useWS } from '~/context/WebSocketContext'
import { useLiveScreen } from '~/components/screen/useLiveScreen'
import { useWatchSlot } from '~/components/screen/watchSlot'
import { failWords } from '~/lib/failWords'
import { fetchScreenActivity, stopScreen, type WatchedScreen } from '~/lib/screenApi'
import { THIS_PHONE } from '~/lib/screenTargets'
import { t } from '~/strings'

const OPEN_KEY = 'hq-screen-watch-open'

export function watchTitle({ who, host, phone }: Pick<WatchedScreen, 'who' | 'host' | 'phone'>): string {
  if (phone) return t('screen_watch_title', { who, name: t('screen_phone_on', { phone, name: host === 'native' ? t('screen_here') : host }) })
  if (host === 'native') return t('screen_watch_title_here', { who })
  if (host === THIS_PHONE) return t('screen_watch_title_phone', { who })
  return t('screen_watch_title', { who, name: host })
}

/** The card's picture is hidden only if the owner hid it last time. */
function savedOpen(): boolean {
  try {
    return window.localStorage.getItem(OPEN_KEY) !== '0'
  } catch {
    return true
  }
}

function keepOpen(open: boolean): void {
  try {
    window.localStorage.setItem(OPEN_KEY, open ? '1' : '0')
  } catch {
    // Private browsing: the choice lasts as long as the page.
  }
}

export function ScreenWatch() {
  const { subscribe, connected } = useWS()
  const [screens, setScreens] = useState<WatchedScreen[]>([])
  /** Answers can come back out of order: only the last one asked for counts. */
  const asked = useRef(0)

  const load = useCallback(() => {
    const mine = ++asked.current
    fetchScreenActivity()
      .then((got) => {
        if (mine === asked.current) setScreens(got.screens)
      })
      // Signed out, offline, or an HQ that serves no screens: there is nothing to show.
      .catch(() => undefined)
  }, [])

  useEffect(() => {
    if (connected) load()
  }, [connected, load])

  useEffect(
    () =>
      subscribe((msg) => {
        if (msg.type === 'screen:change') load()
      }),
    [subscribe, load],
  )

  const latest = screens[0]
  // Nothing tells the page that HQ has finished: the answer says how long it counts for.
  useEffect(() => {
    if (!latest) return
    const timer = window.setTimeout(load, latest.quiet_in_ms + 500)
    return () => window.clearTimeout(timer)
  }, [latest, load])

  if (!latest) return null
  return <Watching key={latest.id} seen={latest} onStopped={load} />
}

function Watching({ seen, onStopped }: { seen: WatchedScreen; onStopped: () => void }) {
  const [open, setOpen] = useState(savedOpen)
  const [failure, setFailure] = useState<string | null>(null)
  const navigate = useNavigate()
  // The Screen page already shows the picture: the card there is the words and Stop.
  const onScreenPage = useRouterState({ select: (s) => s.location.pathname.startsWith('/screen') })
  const slot = useWatchSlot()

  const stop = async () => {
    setFailure(null)
    try {
      await stopScreen(seen.host)
      onStopped()
      return true
    } catch (e) {
      setFailure(failWords(e))
      return false
    }
  }

  const card = (
    <WatchCard
      seen={seen}
      picture={open && !onScreenPage ? <WatchPicture seen={seen} /> : null}
      open={onScreenPage ? undefined : open}
      failure={failure}
      onOpen={(next) => {
        setOpen(next)
        keepOpen(next)
      }}
      onStop={() => void stop()}
      onTakeOver={
        onScreenPage
          ? undefined
          : () =>
              void stop().then((stopped) => {
                if (stopped) void navigate({ to: '/screen', search: { on: seen.id } })
              })
      }
    />
  )
  return onScreenPage && slot ? createPortal(card, slot) : card
}

export function WatchCard({
  seen,
  picture,
  open,
  failure,
  onOpen,
  onStop,
  onTakeOver,
}: {
  seen: WatchedScreen
  picture: ReactNode
  /** Undefined where there is no picture to show or hide. */
  open?: boolean
  failure: string | null
  onOpen: (open: boolean) => void
  onStop: () => void
  onTakeOver?: () => void
}) {
  const title = watchTitle(seen)
  return (
    <section className="hq-watch" aria-label={title}>
      <div className="hq-watch-head">
        <h2 className="a-body-sm">{title}</h2>
        {open !== undefined && (
          <button type="button" className="a-btn quiet compact" aria-expanded={open} aria-label={t(open ? 'screen_watch_hide' : 'screen_watch_show')} onClick={() => onOpen(!open)}>
            {open ? <EyeOff className="a-ic sm" aria-hidden="true" /> : <Eye className="a-ic sm" aria-hidden="true" />}
          </button>
        )}
      </div>
      {picture}
      <p className="a-body-sm" role="status">
        {seen.step}
        {seen.before && <span className="hq-watch-before">{t('screen_watch_before', { step: seen.before })}</span>}
      </p>
      {failure && (
        <p className="a-body-sm hq-screen-note" role="alert">
          {failure}
        </p>
      )}
      <div className="hq-watch-buttons">
        <button type="button" className="a-btn compact" onClick={onStop}>
          {t('screen_watch_stop')}
        </button>
        {onTakeOver && (
          <button type="button" className="a-btn secondary compact" onClick={onTakeOver}>
            {t('screen_watch_take_over')}
          </button>
        )}
      </div>
    </section>
  )
}

/** The live picture, always asked for the data-saving way, with a ring where the last click landed. */
function WatchPicture({ seen }: { seen: WatchedScreen }) {
  const stage = useRef<HTMLDivElement>(null)
  const image = useRef<HTMLCanvasElement>(null)
  const phone = seen.phone
  const {
    seen: painted,
    shape,
    failure,
  } = useLiveScreen({ host: seen.host, phone, display: seen.display, zoomed: false, saver: true }, stage, image)
  return (
    <>
      <div ref={stage} className="hq-watch-stage">
        <div className="hq-watch-picture" style={{ maxWidth: `calc(38vh * ${shape})` }}>
          <canvas ref={image} hidden={!painted} role="img" aria-label={t('screen_picture_label', { name: seen.host })} />
          {painted && seen.click && <span className="hq-watch-ring" aria-hidden="true" style={{ left: `${seen.click[0] * 100}%`, top: `${seen.click[1] * 100}%` }} />}
        </div>
        {!painted && <p className="a-body-sm hq-screen-note">{failure ?? t('screen_looking')}</p>}
      </div>
    </>
  )
}
