import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { placeMenu } from '~/lib/placeMenu'

const ITEMS = '[role^="menuitem"]:not(:disabled)'
const PICKED = '[role="menuitemradio"][aria-checked="true"]'

/**
 * A box that opens beside a button: placed inside the window, closed by Escape, a tap elsewhere or a
 * scroll that moves its button, with the focus moved into it and given back when it closes.
 */
export function usePopover(align: 'start' | 'end' = 'end') {
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const close = useCallback(() => setOpen(false), [])
  /** Closes it and puts the focus back first, so a dialog opened from here returns it to the button too. */
  const dismiss = useCallback(() => {
    trigger.current?.focus({ preventScroll: true })
    setOpen(false)
  }, [])

  useLayoutEffect(() => {
    const box = panel.current
    if (!open || !box || !trigger.current) return
    Object.assign(box.style, { position: 'fixed', left: '0px', top: '0px', maxWidth: 'calc(100vw - 16px)', maxHeight: '', overflowY: 'auto', zIndex: '60' })
    const at = box.getBoundingClientRect()
    const to = placeMenu(trigger.current.getBoundingClientRect(), at, { width: window.innerWidth, height: window.innerHeight }, align)
    // A parent with a transform or a container moves the origin of a fixed box: take it off.
    Object.assign(box.style, { left: `${to.left - at.left}px`, top: `${to.top - at.top}px`, maxHeight: `${to.maxHeight}px` })
    const picked: HTMLElement | null = box.querySelector(PICKED)
    const first: HTMLElement | null = box.querySelector(`input,select,${ITEMS}`)
    const start = picked ?? first
    start?.focus({ preventScroll: true })
  }, [open, align])

  useEffect(() => {
    if (!open) return
    const outside = (e: Event) => {
      const at = e.target as Node
      if (!panel.current?.contains(at) && !trigger.current?.contains(at)) close()
    }
    const moved = (e: Event) => {
      if (trigger.current && (e.target as Node).contains(trigger.current)) close()
    }
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      dismiss()
    }
    document.addEventListener('pointerdown', outside)
    document.addEventListener('scroll', moved, true)
    window.addEventListener('resize', close)
    window.addEventListener('keydown', onKey, true)
    return () => {
      document.removeEventListener('pointerdown', outside)
      document.removeEventListener('scroll', moved, true)
      window.removeEventListener('resize', close)
      window.removeEventListener('keydown', onKey, true)
    }
  }, [open, close, dismiss])

  const toggle = useCallback(() => setOpen((o) => !o), [])
  return { open, close, dismiss, toggle, trigger, panel }
}

/** Arrow keys move between the items of a menu, Home and End jump to its ends, and Tab leaves it. */
function menuKeys(e: KeyboardEvent<HTMLElement>, close: () => void) {
  if (e.key === 'Tab') return close()
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return
  if (e.target instanceof HTMLInputElement && (e.key === 'Home' || e.key === 'End')) return
  const items = [...e.currentTarget.querySelectorAll<HTMLElement>(ITEMS)]
  if (items.length === 0) return
  const at = items.indexOf(document.activeElement as HTMLElement)
  const last = items.length - 1
  let next = 0
  if (e.key === 'End') next = last
  else if (e.key === 'ArrowDown') next = (at + 1) % items.length
  else if (e.key === 'ArrowUp') next = (Math.max(at, 0) + last) % items.length
  e.preventDefault()
  items[next].focus()
}

export interface MenuProps {
  /** What the menu is for. It names the menu, and the button too unless the button shows its own words. */
  label: string
  /** What the button shows: an icon, or words and a chevron. */
  button: ReactNode
  buttonClass?: string
  /** The button shows words of its own, so it is not named again. */
  worded?: boolean
  disabled?: boolean
  align?: 'start' | 'end'
  className?: string
  /** A heading or a filter above the items. */
  head?: ReactNode
  onOpen?: () => void
  /** Items: buttons or links with `role="menuitem"` (or its radio and checkbox kinds) and `.a-menu-item`. A click on one closes the menu. */
  children: ReactNode
}

/** The one small menu: a button, and a list of things to do that opens beside it. */
export function Menu({ label, button, buttonClass = 'a-ib', worded, disabled, align = 'end', className = '', head, onOpen, children }: MenuProps) {
  const menu = usePopover(align)
  return (
    <>
      <button
        ref={menu.trigger}
        type="button"
        className={buttonClass}
        aria-haspopup="menu"
        aria-expanded={menu.open}
        aria-label={worded ? undefined : label}
        disabled={disabled}
        onClick={() => {
          if (!menu.open) onOpen?.()
          menu.toggle()
        }}
      >
        {button}
      </button>
      {menu.open && (
        <div ref={menu.panel} className={`a-menu ${className}`.trim()} onKeyDown={(e) => menuKeys(e, menu.close)}>
          {head}
          <div
            role="menu"
            aria-label={label}
            onClick={(e) => {
              if ((e.target as Element).closest(ITEMS)) menu.dismiss()
            }}
          >
            {children}
          </div>
        </div>
      )}
    </>
  )
}
