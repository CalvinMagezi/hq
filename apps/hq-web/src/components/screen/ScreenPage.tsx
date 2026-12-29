import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type FormEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { PaneHead, Panes } from '~/components/ui/Panes'
import { readEmbedFlag } from '~/lib/embedHost'
import { failWords } from '~/lib/failWords'
import { actOnScreen, fetchScreens, type ScreenAction, type ScreenComputer, type ScreenModifier } from '~/lib/screenApi'
import { PhoneBar } from '~/components/screen/PhoneBar'
import { useElementSize } from '~/components/screen/useElementSize'
import { useTouchLayout } from '~/components/screen/useTouchLayout'
import { setWatchSlot } from '~/components/screen/watchSlot'
import { withHeld } from '~/lib/screenKeys'
import { clampView, fillZoom, FIT, fitSize, MAX_ZOOM, TOUCH_MAX_ZOOM, viewOn, type View } from '~/lib/screenView'
import { keepSaver, megabytes, savedSaver } from '~/lib/screenLive'
import { AddPhone, KeepOut, RestorePhones } from '~/components/screen/AddPhone'
import { ScreenExtras, useUnlock } from '~/components/screen/ScreenExtras'
import { ScreenStates } from '~/components/screen/ScreenStates'
import { useLiveScreen } from '~/components/screen/useLiveScreen'
import { useScreenDesk } from '~/components/screen/useScreenDesk'
import { forComputer, heldKeys, shortcuts, typedClipboard } from '~/lib/screenDesk'
import { screenTargets, THIS_PHONE, type ScreenTarget } from '~/lib/screenTargets'
import { addAction, Gestures, HOLD_MS, keyAction, type Gesture, type Point } from '~/lib/screenGestures'
import { t } from '~/strings'

/** Most actions one call carries (hq-screen). */
const BATCH = 32
/** A finger this far off the picture still means its edge: a menu bar is thin. */
const EDGE_PX = 12
const LAST_KEY = 'hq-screen-last'

const typingOnMac = () => /Mac|iPhone|iPad/.test(navigator.platform)

/** The screen looked at last on this device, so turning the phone or coming back shows it again. */
function lastScreen(): string | undefined {
  try {
    return window.localStorage.getItem(LAST_KEY) ?? undefined
  } catch {
    return undefined
  }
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
  const chosen = usable.find((s) => s.id === computer) ?? usable.find((s) => s.id === lastScreen()) ?? usable[0]
  const touch = useTouchLayout()
  useEffect(() => {
    if (!chosen) return
    try {
      window.localStorage.setItem(LAST_KEY, chosen.id)
    } catch {
      // Private browsing: the first screen is shown next time.
    }
  }, [chosen?.id])
  // With one phone and nothing else, the button is still what says which screen this is.
  const picking = Boolean(chosen?.android) || usable.length > 1
  const problems = [
    ...all.filter((c) => !c.supported || c.host === chosen?.host).flatMap((c) => (c.host === chosen?.host && chosen.phone ? [] : missingWords(c))),
    ...all.flatMap(phoneWords),
  ]

  // A phone says what is wrong with the screen being shown above it, and keeps the rest under More.
  const mine = new Set(touch && chosen ? all.filter((c) => c.host === chosen.host && !chosen.phone).flatMap(missingWords) : [])
  const words = (list: string[]) =>
    list.map((line) => (
      <p key={line} className="hq-screen-note a-body-sm">
        {line}
      </p>
    ))

  // Likewise its lock and battery: above the picture for that computer, the rest under More.
  const onIt = (c: ScreenComputer) => Boolean(chosen) && c.host === chosen!.host && !chosen!.phone
  const above = all.filter(onIt).map((c) => ({ ...c, unlocks: undefined }))
  const below = all.map((c) => (onIt(c) ? { ...c, locked: undefined, power: undefined, sleeps_in_secs: undefined } : c))

  // A locked Mac with no password stored has no Unlock button, so say how to get one.
  const locked = all.find((c) => c.locked === true && onIt(c) && c.unlock !== true && c.platform === 'macos')
  const setUpUnlock = locked && words([t('screen_unlock_setup_technical', { name: nameOf(locked.host) })])

  // The phone app's own bar already says which page this is and has Reload, so there is no head row.
  const inApp = touch && readEmbedFlag()
  const terminals = (
    <Link to="/terminals" className="a-btn compact quiet">
      {t('terminals_title')}
    </Link>
  )

  return (
    <Panes
      detailLabel={t('screen_title')}
      detail={
        <>
          {!inApp && (
            <PaneHead title={t('screen_title')}>
              {terminals}
              <button type="button" className="a-btn quiet compact" onClick={() => void screens.refetch()}>
                {t('screen_check_again')}
              </button>
            </PaneHead>
          )}
          <div className={touch ? 'hq-screen is-touch' : 'hq-screen'}>
            {touch && <div ref={setWatchSlot} className="hq-watch-slot" />}
            {screens.isPending && <p className="hq-screen-note a-body-sm">{t('screen_looking')}</p>}
            {screens.isError && <LoadFailed text={t('act_load_failed', { reason: failWords(screens.error) })} onRetry={() => void screens.refetch()} />}
            {screens.data && usable.length === 0 && <p className="a-body-sm">{t('screen_none')}</p>}
            {picking && (
              <div className="hq-screen-pick" role="group" aria-label={t('screen_computer')}>
                {usable.map((s) => (
                  <button key={s.id} type="button" className={`a-btn compact ${s.id === chosen?.id ? '' : 'secondary'}`} aria-pressed={s.id === chosen?.id} onClick={() => onComputer(s.id)}>
                    {titleOf(s)}
                  </button>
                ))}
              </div>
            )}
            {touch ? words([...mine]) : null}
            <ScreenStates computers={touch ? above : all} nameOf={nameOf} />
            {setUpUnlock}
            {screens.data && <RestorePhones computers={all} nameOf={nameOf} onRestored={screens.refetch} />}
            {chosen && (
              <Remote
                key={chosen.id}
                target={chosen}
                touch={touch}
                onUnlocked={() => void screens.refetch()}
                more={
                  <>
                    <ScreenStates computers={below} nameOf={nameOf} />
                    {words(problems.filter((line) => !mine.has(line)))}
                    <button type="button" className="a-btn compact quiet" onClick={() => void screens.refetch()}>
                      {t('screen_check_again')}
                    </button>
                    {inApp && terminals}
                    {touch && <AddPhone computers={all} nameOf={nameOf} onAdded={screens.refetch} />}
                  </>
                }
              />
            )}
            {inApp && !chosen && terminals}
            {!(touch && chosen) && words(problems)}
            {!(touch && chosen) && <AddPhone computers={all} nameOf={nameOf} onAdded={screens.refetch} />}
          </div>
        </>
      }
    />
  )
}

/** One screen: its picture, and what fingers, a mouse and keys do to it. */
function Remote({ target, touch, more, onUnlocked }: { target: ScreenTarget; touch: boolean; more: ReactNode; onUnlocked: () => void }) {
  const { host, phone, displays, canAct } = target
  const [display, setDisplay] = useState<number | undefined>(undefined)
  const [saver, setSaver] = useState(savedSaver)
  const [view, setView] = useState<View>(FIT)
  const [text, setText] = useState('')
  const [held, setHeld] = useState<ScreenModifier[]>([])
  /** What a click or key could not do. It stays until the next one works: the live picture must not wipe it. */
  const [refused, setRefused] = useState<string | null>(null)
  const [rings, setRings] = useState<{ id: number; left: number; top: number; right: boolean }[]>([])
  const [holding, setHolding] = useState<{ left: number; top: number } | null>(null)
  const ringId = useRef(0)
  const outside = useRef(false)
  /** Where the last click went on the picture: what the keyboard is about to type into. */
  const spot = useRef<{ x: number; y: number } | null>(null)
  const beforeTyping = useRef<View | null>(null)
  const typing = useRef(false)
  const stage = useRef<HTMLDivElement>(null)
  const image = useRef<HTMLCanvasElement>(null)
  const gestures = useRef(new Gestures())
  const queue = useRef<ScreenAction[]>([])
  const sending = useRef(false)
  const hold = useRef<number | undefined>(undefined)
  const [zoomed, setZoomed] = useState(false)
  /** This phone was locked from here: the picture rests until it is asked for again. */
  const [off, setOff] = useState(false)
  /** The picture has this computer's keyboard. */
  const [keysHere, setKeysHere] = useState(false)
  // `shape` narrows a tall picture so its keys stay in reach.
  const { seen, received, shape, failure, poke } = useLiveScreen({ host, phone, display, zoomed, saver }, stage, image, off)
  const room = useElementSize(stage)
  // With fingers the picture is sized to fit all the room; otherwise the page's own width sizes it.
  const base = fitSize(room, shape)
  const most = touch ? TOUCH_MAX_ZOOM : MAX_ZOOM
  const shown = touch ? clampView(view, room, base, most) : view
  useEffect(() => setZoomed(shown.zoom > 1.3), [shown.zoom])
  // The keyboard opening or the phone turning changes the room: what was being typed into stays in sight.
  useLayoutEffect(() => {
    if (!touch) return
    setView((v) => (spot.current && typing.current && v.zoom > 1 ? viewOn(spot.current, v.zoom, room, base, most) : v))
  }, [touch, room.width, room.height, base.width, base.height])
  const mod: ScreenModifier = target.platform === 'macos' ? 'cmd' : 'ctrl'

  const flush = async () => {
    if (sending.current) return
    sending.current = true
    try {
      while (queue.current.length > 0) {
        const batch = queue.current.splice(0, BATCH)
        await actOnScreen(host, display, batch, phone)
        setRefused(null)
        poke.current()
      }
    } catch (e) {
      // What was waiting was aimed at a screen that may not be there any more.
      queue.current = []
      setRefused(failWords(e))
    } finally {
      sending.current = false
    }
  }

  const send = (...wanted: ScreenAction[]) => {
    if (!canAct) return
    const { actions, used } = withHeld(wanted, held)
    if (used) setHeld([])
    for (const action of actions) {
      if (action.type !== 'click' && action.type !== 'drag') continue
      spot.current = action.type === 'drag' ? { x: action.to_x, y: action.to_y } : { x: action.x, y: action.y }
      if (touch) {
        const at = onStage(spot.current)
        const ring = { id: ++ringId.current, ...at, right: action.button === 'right' }
        setRings((all) => [...all.slice(-4), ring])
      }
    }
    queue.current = actions.reduce(addAction, queue.current)
    void flush()
  }

  /** Where a place on the picture (fractions of it) is on the stage. */
  const onStage = (place: { x: number; y: number }) => ({ left: shown.x + place.x * base.width * shown.zoom, top: shown.y + place.y * base.height * shown.zoom })

  const apply = (found: Gesture[]) => {
    for (const g of found) {
      if (g.kind === 'act') {
        // The empty part of a phone's stage is not the edge of the computer's screen.
        if (!outside.current) send(g.action)
      } else {
        const box = stage.current?.getBoundingClientRect()
        if (!box) continue
        beforeTyping.current = null
        setView((was) => {
          const space = { width: box.width, height: touch ? box.height : (image.current?.offsetHeight ?? box.height) }
          const picture = touch ? fitSize(space, shape) : space
          const v = clampView(was, space, picture, most)
          const zoom = Math.min(most, Math.max(1, v.zoom * g.scale))
          const k = zoom / v.zoom
          const cx = g.x - box.left
          const cy = g.y - box.top
          return clampView({ zoom, x: cx - (cx - v.x) * k + g.dx, y: cy - (cy - v.y) * k + g.dy }, space, picture, most)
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

  const release = () => {
    window.clearTimeout(hold.current)
    setHolding(null)
  }
  const offPicture = (e: ReactPointerEvent) => {
    const b = box()
    if (!b) return false
    const past = Math.max(b.left - e.clientX, e.clientX - b.right, b.top - e.clientY, e.clientY - b.bottom)
    return past > EDGE_PX
  }
  const onDown = (e: ReactPointerEvent) => {
    e.currentTarget.setPointerCapture(e.pointerId)
    // A finger on the picture leaves the focus where it is, so the phone's keyboard stays open.
    if (touch && e.pointerType !== 'mouse') e.preventDefault()
    else stage.current?.focus({ preventScroll: true })
    if (e.isPrimary) outside.current = offPicture(e)
    gestures.current.down(point(e))
    release()
    // A buzz and a ring when a resting finger has become a hold.
    if (e.pointerType !== 'mouse') {
      const at = { x: e.clientX, y: e.clientY }
      hold.current = window.setTimeout(() => {
        const s = stage.current?.getBoundingClientRect()
        if (!gestures.current.resting() || !s || outside.current) return
        navigator.vibrate?.(15)
        setHolding({ left: at.x - s.left, top: at.y - s.top })
      }, HOLD_MS)
    }
  }
  const onMove = (e: ReactPointerEvent) => {
    const b = box()
    const found = b ? gestures.current.move(point(e), b) : []
    if (found.length > 0) setHolding(null)
    apply(found)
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
    setRefused(null)
    let raw: string
    try {
      raw = await navigator.clipboard.readText()
    } catch {
      // No permission, or a page not served securely.
      setRefused(t('screen_paste_blocked'))
      return
    }
    const got = typedClipboard(raw)
    if ('text' in got) send({ type: 'type', text: got.text })
    else setRefused(t(got.problem === 'empty' ? 'screen_paste_empty' : 'screen_paste_long'))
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

  const keyboard = (open: boolean) => {
    typing.current = open
    if (!open) {
      if (beforeTyping.current) setView(beforeTyping.current)
      beforeTyping.current = null
    } else if (spot.current && shown.zoom < 2) {
      // Close in on what was last tapped, so what is typed can be read.
      beforeTyping.current = shown
      setView(viewOn(spot.current, Math.max(2.5, fillZoom(room, base)), room, base, most))
    }
  }
  const fill = () => setView(shown.zoom > 1.01 ? FIT : viewOn(spot.current ?? { x: 0.5, y: 0.5 }, fillZoom(room, base), room, base, most))

  const onScreen = display === undefined ? displays.findIndex((d) => d.main) : displays.findIndex((d) => d.index === display)
  const nextDisplay = () => {
    const next = displays[(Math.max(0, onScreen) + 1) % displays.length]!
    setDisplay(next.index)
    setView(FIT)
    spot.current = null
  }

  const modifiers: { label: string; mod: ScreenModifier }[] = target.android
    ? []
    : target.platform === 'macos'
      ? [
          { label: t('screen_key_cmd'), mod: 'cmd' },
          { label: t('screen_key_option'), mod: 'alt' },
          { label: t('screen_key_ctrl'), mod: 'ctrl' },
          { label: t('screen_key_shift'), mod: 'shift' },
        ]
      : [
          { label: t('screen_key_ctrl'), mod: 'ctrl' },
          { label: t('screen_key_alt'), mod: 'alt' },
          { label: t('screen_key_shift'), mod: 'shift' },
          { label: t('screen_key_super'), mod: 'cmd' },
        ]

  const dataRow = (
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
  )
  const unlocking = useUnlock(host, phone, () => {
    setOff(false)
    poke.current()
    onUnlocked()
  })
  const canUnlock = canAct && target.canUnlock === true
  // A phone's bar has its own Unlock button, so only a wide page puts one here.
  const extras = canAct && !phone && (
    <ScreenExtras host={host} name={titleOf(target)} canCopy={target.canCopy} unlock={!touch && canUnlock ? unlocking : undefined} />
  )
  // Only where it can be opened again from here, so nobody shuts themselves out of a phone far away.
  const lockPhone = (serial: string) => {
    setOff(true)
    actOnScreen(host, undefined, [{ type: 'key', key: 'lock' }], serial).catch((e: unknown) => {
      setOff(false)
      setRefused(failWords(e))
    })
  }
  const lock = phone && canAct && canUnlock ? () => lockPhone(phone) : undefined
  const phoneUnlock = !touch && phone && canUnlock && (
    <ScreenExtras host={host} name={titleOf(target)} unlock={unlocking} lock={lock} />
  )

  return (
    <>
      {!touch && displays.length > 1 && (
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
      {unlocking.words && (
        <p className="hq-screen-note a-body-sm" role="status">
          {unlocking.words}
        </p>
      )}
      {off && (
        <div className="hq-screen-told">
          <p className="hq-screen-note a-body-sm" role="status">
            {t('screen_phone_off')}
          </p>
          <button type="button" className="a-btn compact secondary" onClick={() => setOff(false)}>
            {t('screen_look_again')}
          </button>
        </div>
      )}
      {(refused ?? failure) && (
        <p className="a-body-sm" role="alert">
          {refused ?? failure}
        </p>
      )}
      <div className="hq-screen-frame">
      <div
        ref={stage}
        className="hq-screen-stage"
        // Each layout's style sheet sizes the picture from its shape.
        style={!touch && seen ? ({ '--screen-shape': shape } as CSSProperties) : undefined}
        data-tall={(!touch && shape < 1) || undefined}
        onFocus={() => setKeysHere(true)}
        onBlur={() => setKeysHere(false)}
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
        <canvas
          ref={image}
          className="hq-screen-picture"
          hidden={!seen || off}
          style={{ transform: `translate(${shown.x}px, ${shown.y}px) scale(${shown.zoom})`, ...(touch ? base : {}) }}
        />
        {rings.map((r) => (
          <span key={r.id} className={r.right ? 'hq-screen-ring is-right' : 'hq-screen-ring'} style={{ left: r.left, top: r.top }} aria-hidden="true" onAnimationEnd={() => setRings((all) => all.filter((o) => o.id !== r.id))} />
        ))}
        {holding && <span className="hq-screen-ring is-held" style={holding} aria-hidden="true" />}
        {!seen && !failure && <p className="hq-screen-note a-body-sm">{t('screen_looking')}</p>}
      </div>
      </div>
      {touch ? (
        <>
          {!canAct && <p className="hq-screen-note a-body-sm">{t('screen_view_only')}</p>}
          <PhoneBar
            canAct={canAct}
            // The keys a computer's own keyboard cannot send are for the wide layout.
            keys={keys.filter((k) => k.only !== 'hq-screen-desk')}
            modifiers={modifiers}
            held={held}
            onHeld={setHeld}
            send={send}
            filled={shown.zoom > 1.01}
            onFill={fill}
            display={displays.length > 1 ? { n: (displays[Math.max(0, onScreen)]?.index ?? 0) + 1, onNext: nextDisplay } : undefined}
            onKeyboard={keyboard}
            unlock={canUnlock ? { busy: unlocking.busy, onPress: unlocking.unlock } : undefined}
            lock={lock}
          >
            {extras}
            {phone && canAct && <KeepOut host={host} phone={phone} />}
            {dataRow}
            {more}
          </PhoneBar>
        </>
      ) : (
        <>
          <div className="hq-screen-under">
            {dataRow}
            {extras}
            {phoneUnlock}
            {phone && canAct && <KeepOut host={host} phone={phone} />}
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
                {keysHere ? t('screen_desk_typing') : t('screen_desk_click')}
              </p>
            </>
          ) : (
            <p className="hq-screen-note a-body-sm">{t('screen_view_only')}</p>
          )}
        </>
      )}
    </>
  )
}
