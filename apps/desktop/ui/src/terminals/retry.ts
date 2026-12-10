// How long a terminal waits before attaching to its shell again, after the host went away or did not answer.

const FIRST_MS = 500
const MAX_MS = 4000

/** The wait before the `n`th try (1 is the first): 0.5 s, 1 s, 2 s, then 4 s. Long enough in all to outlast a host that is
 * starting again after an update, short enough that a pane which is really gone says so quickly. */
export function reopenDelay(n: number): number {
  return Math.min(MAX_MS, FIRST_MS * 2 ** Math.max(0, n - 1))
}
