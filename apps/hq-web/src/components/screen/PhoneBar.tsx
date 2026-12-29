// What sits under the picture on a phone or tablet: the keys a touch keyboard does not have, the
// keyboard itself, and the rest one tap away. The picture takes all the height this leaves.
import { useRef, useState, type FormEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react'
import { flushSync } from 'react-dom'
import { CornerDownLeft, Ellipsis, Keyboard, Lock, LockOpen, Maximize2, Minimize2, SendHorizontal, X } from 'lucide-react'
import type { ScreenAction, ScreenModifier } from '~/lib/screenApi'
import { typedOne } from '~/lib/screenKeys'
import { t } from '~/strings'

/** A tap on a button here must not take the focus, or the phone's keyboard closes. */
function keepFocus(e: ReactPointerEvent) {
  if (!(e.target as HTMLElement).closest('input, textarea')) e.preventDefault()
}

export interface PhoneKey {
  label: string
  action: ScreenAction
}

export function PhoneBar({
  canAct,
  keys,
  modifiers,
  held,
  onHeld,
  send,
  filled,
  onFill,
  display,
  onKeyboard,
  unlock,
  lock,
  children,
}: {
  canAct: boolean
  keys: PhoneKey[]
  modifiers: { label: string; mod: ScreenModifier }[]
  held: ScreenModifier[]
  onHeld: (held: ScreenModifier[]) => void
  send: (...actions: ScreenAction[]) => void
  /** The view is zoomed in, so the button says Fit. */
  filled: boolean
  onFill: () => void
  /** Which display is shown and the way to the next, where there is more than one. */
  display?: { n: number; onNext: () => void }
  onKeyboard: (open: boolean) => void
  /** Opening the lock screen, where a password or PIN is stored for it. */
  unlock?: { busy: boolean; onPress: () => void }
  /** Turning a phone's screen off, where it can also be opened again from here. */
  lock?: () => void
  /** What More shows. It stays in the page, so what it fetched is not lost when it is closed. */
  children: ReactNode
}) {
  const [typing, setTyping] = useState(false)
  const [more, setMore] = useState(false)
  const [text, setText] = useState('')
  const field = useRef<HTMLInputElement>(null)

  const keyboard = (open: boolean) => {
    // The field must be there and focused while the tap is still being handled, or Android shows no keyboard.
    flushSync(() => {
      setTyping(open)
      if (open) setMore(false)
    })
    onKeyboard(open)
    if (open) field.current?.focus()
  }

  const type = (enter: boolean) => {
    if (!text) {
      if (enter) send({ type: 'key', key: 'return' })
      return
    }
    send({ type: 'type', text }, ...(enter ? [{ type: 'key', key: 'return' } as const] : []))
    setText('')
  }

  return (
    <div className="hq-phone-bar" onPointerDown={keepFocus}>
      {more && canAct && <p className="hq-screen-note a-body-sm">{t('screen_help_touch')}</p>}
      <div className="hq-phone-more" hidden={!more}>
        {children}
      </div>
      {canAct && (
        <div className="hq-screen-keys">
          {modifiers.map(({ label, mod }) => {
            const on = held.includes(mod)
            return (
              <button key={mod} type="button" className={`a-btn compact ${on ? '' : 'secondary'}`} aria-pressed={on} onClick={() => onHeld(on ? held.filter((m) => m !== mod) : [...held, mod])}>
                {label}
              </button>
            )
          })}
          {keys.map((k) => (
            <button key={k.label} type="button" className="a-btn compact tonal" onClick={() => send(k.action)}>
              {k.label}
            </button>
          ))}
        </div>
      )}
      {typing ? (
        <form
          className="hq-phone-type"
          onSubmit={(e: FormEvent) => {
            e.preventDefault()
            type(true)
          }}
        >
          <input
            ref={field}
            value={text}
            onChange={(e) => {
              const one = held.length > 0 ? typedOne(text, e.target.value) : null
              // With a modifier held, the next letter is a shortcut and never lands in the field.
              if (one) send({ type: 'type', text: one })
              else setText(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key !== 'Backspace' || text) return
              e.preventDefault()
              send({ type: 'key', key: 'backspace' })
            }}
            aria-label={t('screen_type_label')}
            placeholder={t('screen_type_label')}
            enterKeyHint="send"
            autoComplete="off"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
          />
          <button type="button" className="a-btn compact secondary" aria-label={t('screen_type_send')} disabled={!text} onClick={() => type(false)}>
            <SendHorizontal className="a-ic sm" aria-hidden="true" />
          </button>
          <button type="submit" className="a-btn compact" aria-label={t('screen_type_enter')}>
            <CornerDownLeft className="a-ic sm" aria-hidden="true" />
          </button>
          <button type="button" className="a-btn compact quiet" aria-label={t('screen_keyboard_close')} onClick={() => keyboard(false)}>
            <X className="a-ic sm" aria-hidden="true" />
          </button>
        </form>
      ) : (
        <div className="hq-phone-tools">
          {canAct && (
            <button type="button" className="a-btn compact" onClick={() => keyboard(true)}>
              <Keyboard className="a-ic sm" aria-hidden="true" />
              <span className="hq-phone-word">{t('screen_keyboard')}</span>
            </button>
          )}
          <button type="button" className="a-btn compact secondary" onClick={onFill}>
            {filled ? <Minimize2 className="a-ic sm" aria-hidden="true" /> : <Maximize2 className="a-ic sm" aria-hidden="true" />}
            <span className="hq-phone-word">{t(filled ? 'screen_fit' : 'screen_fill')}</span>
          </button>
          {unlock && (
            <button type="button" className="a-btn compact secondary" disabled={unlock.busy} onClick={unlock.onPress}>
              <LockOpen className="a-ic sm" aria-hidden="true" />
              <span className="hq-phone-word">{t(unlock.busy ? 'screen_unlocking' : 'screen_unlock')}</span>
            </button>
          )}
          {lock && (
            <button type="button" className="a-btn compact secondary" onClick={lock}>
              <Lock className="a-ic sm" aria-hidden="true" />
              <span className="hq-phone-word">{t('screen_key_lock')}</span>
            </button>
          )}
          {display && (
            <button type="button" className="a-btn compact secondary" onClick={display.onNext}>
              {t('screen_display', { n: display.n })}
            </button>
          )}
          <button type="button" className={`a-btn compact ${more ? 'tonal' : 'quiet'}`} aria-label={t('screen_more')} aria-expanded={more} onClick={() => setMore(!more)}>
            <Ellipsis className="a-ic sm" aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  )
}
