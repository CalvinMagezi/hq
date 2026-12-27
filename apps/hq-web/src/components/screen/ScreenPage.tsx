import { useQuery } from '@tanstack/react-query'
import { useRef, useState, type CSSProperties, type FormEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { failWords } from '~/lib/failWords'
import { actOnScreen, fetchScreens, type ScreenAction, type ScreenComputer, type ScreenModifier } from '~/lib/screenApi'
import { keepSaver, megabytes, savedSaver } from '~/lib/screenLive'
import { ScreenExtras } from '~/components/screen/ScreenExtras'
import { useLiveScreen } from '~/components/screen/useLiveScreen'
import { useScreenDesk } from '~/components/screen/useScreenDesk'
import { forComputer, heldKeys, shortcuts, typedClipboard } from '~/lib/screenDesk'
import { keepScreen, savedScreen } from '~/lib/screenTargets'
import { screenTargets, THIS_PHONE, type ScreenTarget } from '~/lib/screenTargets'
import { addAction, Gestures, HOLD_MS, keyAction, type Gesture, type Point } from '~/lib/screenGestures'
import { t } from '~/strings'

/** Most actions one call carries (hq-screen). */
const BATCH = 32
const MAX_ZOOM = 5

interface View {
  zoom: number
  x: number
  y: number
}

const FIT: View = { zoom: 1, x: 0, y: 0 }

const typingOnMac = () => /Mac|iPhone|iPad/.test(navigator.platform)

/** Keeps the picture covering the stage: it cannot be pushed off to one side. */
function clampView(view: View, width: number, height: number): View {
  const zoom = Math.min(MAX_ZOOM, Math.max(1, view.zoom))
  const within = (v: number, size: number) => Math.min(0, Math.max(size * (1 - zoom), v))
  return { zoom, x: within(view.x, width), y: within(view.y, height) }
}

/** The name a person reads for a computer. `native` is the one HQ itself runs on. */
const nameOf = (host: string) => (host === 'native' ? t('screen_here') : host === THIS_PHONE ? t('screen_this_phone') : host)

/** What a screen is called: a computer, or a phone on a computer. */
const titleOf = (s: ScreenTarget) => (s.phone ? t('screen_phone_on', { phone: s.model ?? s.phone, name: nameOf(s.host) }) : nameOf(s.host))

function missingWords(c: ScreenComputer): string[] {
  const name = nameOf(c.host)
  if (!c.reachable) return [t('screen_unreachable', { name })]
  const missing = c.missing ?? []
  const words = [
    ...(missing.includes('screen_recording') ? [t('screen_missing_recording', { name })] : []),
    ...(missing.includes('accessibility') || missing.includes('input') ? [t('screen_missing_accessibility', { name })] : []),
  ]
  // A computer that answers but has nothing to show says why in its note.
  if (words.length === 0 && (!c.supported || (c.can_look === false && c.note))) words.push(t('screen_cannot', { name, reason: c.note ?? '' }))
  return words
}

/** The phones on a computer that cannot be shown yet, and what to do about each. */
function phoneWords(c: ScreenComputer): string[] {
  return (c.phones ?? [])
    .filter((p) => p.state !== 'ready')
    .map((p) => t(p.state === 'unauthorized' ? 'screen_phone_unauthorized' : 'screen_phone_offline', { phone: p.model, name: nameOf(c.host) }))
}

export function ScreenPage({ computer, onComputer }: { computer: string | undefined; onComputer: (host: string) => void }) {
  const screens = useQuery({ queryKey: ['screens'], queryFn: fetchScreens, staleTime: 10_000 })
  const all = screens.data?.computers ?? []
  const usable = screenTargets(all)
  // The address says which screen; without one, the screen looked at last.
  const chosen = usable.find((s) => s.id === computer) ?? usable.find((s) => s.id === savedScreen()) ?? usable[0]
  // With one phone and nothing else, the button is still what says which screen this is.
  const picking = Boolean(chosen?.android) || usable.length > 1
  const problems = [
    ...all.filter((c) => !c.supported || c.host === chosen?.host).flatMap((c) => (c.host === chosen?.host && chosen.phone ? [] : missingWords(c))),
    ...all.flatMap(phoneWords),
  ]

  return (
    <Panes
      detailLabel={t('screen_title')}
      detail={
        <>
          <PaneHead title={t('screen_title')}>
            <button type="button" className="a-btn quiet compact" onClick={() => void screens.refetch()}>
              {t('screen_check_again')}
            </button>
          </PaneHead>
          <div className="hq-screen">
            {screens.isPending && <p className="hq-screen-note a-body-sm">{t('screen_looking')}</p>}
            {screens.isError && <LoadFailed text={failWords(screens.error)} onRetry={() => void screens.refetch()} />}
            {screens.data && usable.length === 0 && <p className="a-body-sm">{t('screen_none')}</p>}
            {picking && (
              <div className="hq-screen-pick" role="group" aria-label={t('screen_computer')}>
                {usable.map((s) => (
                  <button key={s.id} type="button" className={`a-btn compact ${s.id === chosen?.id ? '' : 'secondary'}`} aria-pressed={s.id === chosen?.id} onClick={() => {
                    keepScreen(s.id)
                    onComputer(s.id)
                  }}>
                    {titleOf(s)}
                  </button>
                ))}
              </div>
            )}
            {chosen && <Remote key={chosen.id} target={chosen} />}
            {problems.map((words) => (
              <p key={words} className="hq-screen-note a-body-sm">
                {words}
              </p>
            ))}
          </div>
        </>
      }
    />
  )
}

/** One screen: its picture, and what fingers, a mouse and keys do to it. */
function Remote({ target }: { target: ScreenTarget }) {
  const { host, phone, displays, canAct } = target
  const [display, setDisplay] = useState<number | undefined>(undefined)
  const [saver, setSaver] = useState(savedSaver)
  const [view, setView] = useState<View>(FIT)
  const [text, setText] = useState('')
  const stage = useRef<HTMLDivElement>(null)
  const image = useRef<HTMLCanvasElement>(null)
  const gestures = useRef(new Gestures())
  const queue = useRef<ScreenAction[]>([])
  const sending = useRef(false)
  const hold = useRef<number | undefined>(undefined)
  const zoomed = view.zoom > 1.3
  /** The picture has the keyboard. */
  const [typing, setTyping] = useState(false)
  // `shape` narrows a tall picture so its keys stay in reach.
  const { seen, received, shape, failure, setFailure, poke } = useLiveScreen({ host, phone, display, zoomed, saver }, stage, image)
  const mod: ScreenModifier = target.platform === 'macos' ? 'cmd' : 'ctrl'

  const flush = async () => {
    if (sending.current) return
    sending.current = true
    try {
      while (queue.current.length > 0) {
        const batch = queue.current.splice(0, BATCH)
        await actOnScreen(host, display, batch, phone)
        poke.current()
      }
    } catch (e) {
      // What was waiting was aimed at a screen that may not be there any more.
      queue.current = []
      setFailure(failWords(e))
    } finally {
      sending.current = false
    }
  }

  const send = (...actions: ScreenAction[]) => {
    if (!canAct) return
    queue.current = actions.reduce(addAction, queue.current)
    void flush()
  }

  const apply = (found: Gesture[]) => {
    for (const g of found) {
      if (g.kind === 'act') send(g.action)
      else {
        const box = stage.current?.getBoundingClientRect()
        if (!box) continue
        setView((v) => {
          const zoom = Math.min(MAX_ZOOM, Math.max(1, v.zoom * g.scale))
          const k = zoom / v.zoom
          const cx = g.x - box.left
          const cy = g.y - box.top
          const height = image.current?.offsetHeight ?? box.height
          return clampView({ zoom, x: cx - (cx - v.x) * k + g.dx, y: cy - (cy - v.y) * k + g.dy }, box.width, height)
        })
      }
    }
  }

  const point = (e: ReactPointerEvent): Point => ({
    id: e.pointerId,
    x: e.clientX,
    y: e.clientY,
    time: e.timeStamp,
    mouse: e.pointerType === 'mouse',
    button: e.button,
    mods: e.pointerType === 'mouse' ? heldKeys(e) : undefined,
  })
  const box = () => image.current?.getBoundingClientRect()

  const release = () => window.clearTimeout(hold.current)
  const onDown = (e: ReactPointerEvent) => {
    e.currentTarget.setPointerCapture(e.pointerId)
    stage.current?.focus({ preventScroll: true })
    gestures.current.down(point(e))
    release()
    // A buzz when a resting finger has become a hold.
    if (e.pointerType !== 'mouse') {
      hold.current = window.setTimeout(() => {
        if (gestures.current.resting()) navigator.vibrate?.(15)
      }, HOLD_MS)
    }
  }
  const onMove = (e: ReactPointerEvent) => {
    const b = box()
    if (b) apply(gestures.current.move(point(e), b))
  }
  const onUp = (e: ReactPointerEvent) => {
    release()
    const b = box()
    if (b) apply(gestures.current.up(point(e), b))
  }

  const theirMac = target.platform === 'macos'
  const fromKeys = (action: ScreenAction) => forComputer(action, typingOnMac(), theirMac)
  useScreenDesk({
    stage,
    image,
    send,
    zoom: (scale, x, y) => apply([{ kind: 'view', scale, x, y, dx: 0, dy: 0 }]),
    hovers: canAct && !target.android,
  })

  const pasteMine = async () => {
    setFailure(null)
    let raw: string
    try {
      raw = await navigator.clipboard.readText()
    } catch {
      // No permission, or a page not served securely.
      setFailure(t('screen_paste_blocked'))
      return
    }
    const got = typedClipboard(raw)
    if ('text' in got) send({ type: 'type', text: got.text })
    else setFailure(t(got.problem === 'empty' ? 'screen_paste_empty' : 'screen_paste_long'))
  }

  const type = (e: FormEvent, enter: boolean) => {
    e.preventDefault()
    if (!text) return
    send({ type: 'type', text }, ...(enter ? [{ type: 'key', key: 'return' } as const] : []))
    setText('')
  }

  const phoneKeys = (['back', 'homescreen', 'recents', 'wake'] as const).map((key) => ({ label: t(`screen_key_${key}`), action: { type: 'key', key } as ScreenAction }))
  // A phone takes no Tab, Escape or Select all from a cable: it has its own four keys instead.
  // `plain` keys are on any real keyboard, so a computer with one is not shown them.
  const plain: { label: string; action: ScreenAction }[] = [
    { label: t('screen_key_enter'), action: { type: 'key', key: 'return' } },
    ...(target.android
      ? []
      : [
          { label: t('screen_key_tab'), action: { type: 'key', key: 'tab' } as ScreenAction },
          { label: t('screen_key_esc'), action: { type: 'key', key: 'escape' } as ScreenAction },
        ]),
    { label: t('screen_key_backspace'), action: { type: 'key', key: 'backspace' } },
    { label: t('screen_key_copy'), action: { type: 'key', key: 'c', mods: [mod] } },
    { label: t('screen_key_paste'), action: { type: 'key', key: 'v', mods: [mod] } },
    ...(target.android ? [] : [{ label: t('screen_key_select_all'), action: { type: 'key', key: 'a', mods: [mod] } as ScreenAction }]),
    { label: '←', action: { type: 'key', key: 'left' } },
    { label: '↑', action: { type: 'key', key: 'up' } },
    { label: '↓', action: { type: 'key', key: 'down' } },
    { label: '→', action: { type: 'key', key: 'right' } },
  ]
  const keys: { label: string; action: ScreenAction; only?: 'hq-screen-on-keyboard' | 'hq-screen-desk' }[] = [
    ...(target.android ? phoneKeys : []),
    ...plain.map((k) => ({ ...k, only: 'hq-screen-on-keyboard' as const })),
    ...shortcuts(target.platform).map((k) => ({ label: t(`screen_shortcut_${k.id}`), action: k.action, only: 'hq-screen-desk' as const })),
  ]

  return (
    <>
      {displays.length > 1 && (
        <div className="hq-screen-pick" role="group" aria-label={t('screen_displays')}>
          {displays.map((d) => {
            const on = display === undefined ? d.main : display === d.index
            return (
              <button
                key={d.index}
                type="button"
                className={`a-btn compact ${on ? 'tonal' : 'quiet'}`}
                aria-pressed={on}
                onClick={() => {
                  setDisplay(d.index)
                  setView(FIT)
                }}
              >
                {t('screen_display', { n: d.index + 1 })}
              </button>
            )
          })}
        </div>
      )}
      {failure && <p className="a-body-sm" role="alert">{failure}</p>}
      <div className="hq-screen-frame">
      <div
        ref={stage}
        className="hq-screen-stage"
        // Each layout's style sheet sizes the picture from its shape.
        style={seen ? ({ '--screen-shape': shape } as CSSProperties) : undefined}
        data-tall={shape < 1 || undefined}
        onFocus={() => setTyping(true)}
        onBlur={() => setTyping(false)}
        tabIndex={0}
        role="application"
        aria-label={t('screen_picture_label', { name: titleOf(target) })}
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerCancel={(e) => {
          release()
          gestures.current.cancel(e.pointerId)
        }}
        onKeyDown={(e) => {
          // Cmd Shift V types what this device has copied; Cmd V alone pastes what the computer has.
          if (canAct && e.metaKey && e.shiftKey && e.key.toLowerCase() === 'v') {
            e.preventDefault()
            e.stopPropagation()
            void pasteMine()
            return
          }
          const action = keyAction(e)
          if (!action) return
          e.preventDefault()
          e.stopPropagation()
          send(fromKeys(action))
        }}
      >
        <canvas ref={image} className="hq-screen-picture" hidden={!seen} style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.zoom})` }} />
        {!seen && !failure && <p className="hq-screen-note a-body-sm">{t('screen_looking')}</p>}
      </div>
      </div>
      <div className="hq-screen-under">
      <div className="hq-screen-data a-body-sm">
        <label>
          <input
            type="checkbox"
            checked={saver}
            onChange={(e) => {
              setSaver(e.target.checked)
              keepSaver(e.target.checked)
            }}
          />
          {t('screen_data_saver')}
        </label>
        {received > 0 && <span>{t('screen_data_used', { mb: megabytes(received) })}</span>}
      </div>
      {canAct && !phone && <ScreenExtras host={host} name={titleOf(target)} canCopy={target.canCopy} canUnlock={target.canUnlock} onUnlocked={() => poke.current()} />}
      </div>
      {canAct ? (
        <>
          <div className="hq-screen-bar">
          <div className="hq-screen-keys">
            {view.zoom > 1 && (
              <button type="button" className="a-btn compact secondary" onClick={() => setView(FIT)}>
                {t('screen_fit')}
              </button>
            )}
            {keys.map((k) => (
              <button key={k.label} type="button" className={`a-btn compact tonal ${k.only ?? ''}`} onClick={() => send(k.action)}>
                {k.label}
              </button>
            ))}
            <button type="button" className="a-btn compact tonal hq-screen-desk" onClick={() => void pasteMine()}>
              {t('screen_paste_mine')}
            </button>
          </div>
          <form className="hq-screen-type" onSubmit={(e) => type(e, true)}>
            <input value={text} onChange={(e) => setText(e.target.value)} aria-label={t('screen_type_label')} placeholder={t('screen_type_label')} autoComplete="off" autoCapitalize="off" spellCheck={false} />
            <button type="button" className="a-btn compact secondary" disabled={!text} onClick={(e) => type(e, false)}>
              {t('screen_type_send')}
            </button>
            <button type="submit" className="a-btn compact" disabled={!text}>
              {t('screen_type_enter')}
            </button>
          </form>
          </div>
          <p className="hq-screen-note a-body-sm hq-screen-touch">{t(target.android ? 'screen_help_phone' : 'screen_help')}</p>
          <p className="hq-screen-note a-body-sm hq-screen-desk" aria-live="polite">
            {typing ? t('screen_desk_typing', { name: titleOf(target) }) : t('screen_desk_click')}
          </p>
        </>
      ) : (
        <p className="hq-screen-note a-body-sm">{t('screen_view_only')}</p>
      )}
    </>
  )
}
