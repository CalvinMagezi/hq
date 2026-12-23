// The calm line that says the terminal host is not answering, and what to do about it.
// One missed look is not shown: the host can be restarting, and a line that blinks on and off
// is worse than none. Two in a row are.

import { t as say } from '../../../../hq-web/src/strings'

export const MISSES_BEFORE_SHOWN = 2

export interface HostState {
  misses: number
  /** Whether the line is on screen. */
  shown: boolean
}

export function nextHostState(prev: HostState, reachable: boolean, settled: boolean): HostState {
  if (reachable || !settled) return { misses: 0, shown: false }
  const misses = prev.misses + 1
  return { misses, shown: misses >= MISSES_BEFORE_SHOWN }
}

export const HOST_DOWN_WORDS = say('term_host_down')
export const HOST_DOWN_ACTION = say('term_start_it')
export const HOST_STARTING = say('term_starting_it')
