// What the owner should know about each computer before using its screen: locked, running on its
// battery, about to sleep, and the last times it was unlocked from afar (screen_state.rs).
import type { ScreenComputer, ScreenUnlockRecord } from './screenApi'

/** A computer that will sleep within this long is about to. */
export const SLEEPING_SOON_SECS = 180

export type ScreenFact = { kind: 'locked' } | { kind: 'battery'; percent?: number } | { kind: 'sleeping' }

export interface ScreenStateOf {
  host: string
  facts: ScreenFact[]
  /** The latest first. */
  unlocks: ScreenUnlockRecord[]
}

/** The computers that have something to say, in the order given. A reading that is absent is unknown and says nothing. */
export function screenStates(computers: ScreenComputer[]): ScreenStateOf[] {
  return computers.flatMap((c) => {
    const facts: ScreenFact[] = [
      ...(c.locked === true ? [{ kind: 'locked' } as const] : []),
      ...(c.power?.on_charger === false ? [{ kind: 'battery', percent: c.power.battery_percent } as const] : []),
      ...(c.sleeps_in_secs !== undefined && c.sleeps_in_secs <= SLEEPING_SOON_SECS ? [{ kind: 'sleeping' } as const] : []),
    ]
    const unlocks = c.unlocks ?? []
    return facts.length || unlocks.length ? [{ host: c.host, facts, unlocks }] : []
  })
}
