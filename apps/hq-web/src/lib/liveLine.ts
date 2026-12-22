// The one live line above a streaming reply: what HQ is doing now, as a sentence, replaced by the next
// step and never stacked. After ten seconds the line offers Stop, so a slow reply always has a way out.
import type { PluralKey, StringKey } from '~/strings'
import { wordsFor, type StepWords } from './stepText'
import { unwrapArgs } from './subagentHelpers'

/** How long a reply runs before its line offers Stop. */
export const STOP_AFTER_MS = 10_000

interface StepLike {
  toolName: string
  status: 'running' | 'done'
  inputArgs?: Record<string, unknown>
  words?: StepWords
}

/** The sentence for the step running now; null between steps, so the line can say what HQ does instead. */
export function liveSentence(steps: StepLike[]): StepWords | null {
  const running = [...steps].reverse().find((s) => s.status === 'running')
  return running ? wordsFor(running) : null
}

const HELPER_TOOLS = new Set(['spawn_subagents', 'agent_delegate', 'harness_session_spawn'])

/**
 * What the line says when no step is running: HQ is waiting on the model, which is never idle time.
 * It names the phase, the steps done so far and the helpers that have reported back.
 */
export function idleLine(
  steps: StepLike[],
  thinking: boolean,
  runningHelpers = 0,
): { key: StringKey; params?: Record<string, string> } | { plural: PluralKey; count: number } {
  if (thinking) return { key: 'chat_live_thinking' }
  if (runningHelpers > 0) return { plural: 'chat_live_helpers_working', count: runningHelpers }
  const done = steps.filter((s) => s.status === 'done')
  if (done.length === 0) return { key: 'chat_live_reading' }
  const helpers = done.filter((s) => HELPER_TOOLS.has(unwrapArgs(s.toolName, s.inputArgs)[0])).length
  if (helpers > 0) return { key: 'chat_live_after_helpers', params: { n: String(done.length) } }
  return { key: 'chat_live_next_step', params: { n: String(done.length) } }
}

/** Whole seconds a turn has run; never negative, so a clock set back does not show "-3 s". */
export function secondsRunning(startedAt: number | undefined, now: number): number {
  if (startedAt === undefined) return 0
  return Math.max(0, Math.floor((now - startedAt) / 1000))
}

/** A single step running this long is flagged, so a hung tool call is seen and not guessed at. */
export const SLOW_STEP_MS = 90_000

/** Whole seconds the longest-running step has run once it passes `SLOW_STEP_MS`, else null. */
export function slowStepSeconds(steps: Array<StepLike & { startedAt: number }>, now: number): number | null {
  const running = steps.filter((s) => s.status === 'running')
  if (running.length === 0) return null
  const oldest = Math.min(...running.map((s) => s.startedAt))
  return now - oldest >= SLOW_STEP_MS ? Math.floor((now - oldest) / 1000) : null
}

export function stopOffered(startedAt: number | undefined, now: number): boolean {
  return startedAt !== undefined && now - startedAt >= STOP_AFTER_MS
}
