// Modifier keys held from the phone's own buttons: there is no keyboard to hold them on, so one is
// tapped on, goes with the next click or key, and lets go.

import type { ScreenAction, ScreenModifier } from './screenApi'

/** Whether a held modifier can go with this action. Text of more than one character takes none. */
function takes(action: ScreenAction): boolean {
  if (action.type === 'click' || action.type === 'key') return true
  return action.type === 'type' && [...action.text].length === 1 && action.text !== '\n'
}

/** The actions with the held modifiers on the first that can take them, and whether one did. */
export function withHeld(actions: ScreenAction[], held: ScreenModifier[]): { actions: ScreenAction[]; used: boolean } {
  const at = held.length > 0 ? actions.findIndex(takes) : -1
  if (at < 0) return { actions, used: false }
  return {
    used: true,
    actions: actions.map((action, i) => {
      if (i !== at) return action
      if (action.type === 'type') {
        return { type: 'key', key: action.text === ' ' ? 'space' : action.text.toLowerCase(), mods: held }
      }
      if (action.type === 'click' || action.type === 'key') return { ...action, mods: [...new Set([...(action.mods ?? []), ...held])] }
      return action
    }),
  }
}

/** The one character a keystroke added to the field, or null when it did something else. */
export function typedOne(before: string, after: string): string | null {
  if (!after.startsWith(before)) return null
  const added = [...after.slice(before.length)]
  return added.length === 1 ? added[0]! : null
}
