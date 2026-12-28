// What a mouse and a real keyboard add to the Screen page. screenGestures.ts has what fingers do.
import type { ScreenAction, ScreenModifier } from './screenApi'

const WHEEL_PX_PER_LINE = 40
/** Most characters one call types (hq-screen). */
export const MAX_TYPED = 4000

/** Wheel and trackpad movement, both ways, saved up until it is a whole line. */
export class Wheel {
  private x = 0
  private y = 0

  add(e: { deltaX: number; deltaY: number; deltaMode: number }): { dx: number; dy: number } | null {
    // Some browsers count the wheel in lines or pages, not pixels.
    const px = e.deltaMode === 1 ? WHEEL_PX_PER_LINE : e.deltaMode === 2 ? WHEEL_PX_PER_LINE * 10 : 1
    this.x += e.deltaX * px
    this.y += e.deltaY * px
    const dx = Math.trunc(this.x / WHEEL_PX_PER_LINE)
    const dy = Math.trunc(this.y / WHEEL_PX_PER_LINE)
    if (dx === 0 && dy === 0) return null
    this.x -= dx * WHEEL_PX_PER_LINE
    this.y -= dy * WHEEL_PX_PER_LINE
    return { dx, dy }
  }
}

/** The keys held during a mouse click, so Cmd click and Shift click reach the computer. */
export function heldKeys(e: { metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }): ScreenModifier[] {
  return [
    ...(e.metaKey ? (['cmd'] as const) : []),
    ...(e.ctrlKey ? (['ctrl'] as const) : []),
    ...(e.altKey ? (['alt'] as const) : []),
    ...(e.shiftKey ? (['shift'] as const) : []),
  ]
}

/** Cmd on a Mac keyboard means Ctrl to every other system, so Cmd C still copies there. */
export function forComputer(action: ScreenAction, typingOnMac: boolean, theirsIsMac: boolean): ScreenAction {
  if (!typingOnMac || theirsIsMac || (action.type !== 'key' && action.type !== 'click') || !action.mods?.includes('cmd')) return action
  return { ...action, mods: [...new Set(action.mods.map((m) => (m === 'cmd' ? 'ctrl' : m)))] }
}

export type ShortcutId = 'switch_app' | 'spotlight' | 'close' | 'quit' | 'switch_window'

/** Key presses a browser or the owner's own system keeps for itself, so each gets a button. */
export function shortcuts(platform: string | undefined): { id: ShortcutId; action: ScreenAction }[] {
  if (platform === 'android') return []
  const key = (name: string, ...mods: ScreenModifier[]): ScreenAction => ({ type: 'key', key: name, mods })
  if (platform === 'macos') {
    return [
      { id: 'switch_app', action: key('tab', 'cmd') },
      { id: 'spotlight', action: key('space', 'cmd') },
      { id: 'close', action: key('w', 'cmd') },
      { id: 'quit', action: key('q', 'cmd') },
    ]
  }
  return [
    { id: 'switch_window', action: key('tab', 'alt') },
    { id: 'close', action: key('f4', 'alt') },
  ]
}

/** This device's clipboard as something to type, or why it cannot be. Half a code or password is worse than none. */
export function typedClipboard(raw: string): { text: string } | { problem: 'empty' | 'long' } {
  // eslint-disable-next-line no-control-regex
  const text = raw.replace(/\r\n?/g, '\n').replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, '')
  if (!text) return { problem: 'empty' }
  if ([...text].length > MAX_TYPED) return { problem: 'long' }
  return { text }
}
