// What a reply did, in plain words. HQ decides the line for each tool call (crates/hq-core/src/step_words.rs)
// and sends a key and its names with the step; this file only draws it.
import { t, type StringKey } from '~/strings'
import { en } from '~/strings/en.gen'

/** One line of "What I did", as HQ sent it. */
export interface StepWords {
  key: string
  params?: Record<string, string>
}

interface SpokenStep {
  toolName: string
  words?: StepWords
}

/** Reads the `step` of a frame or a saved step; anything else is no line. */
export function toStepWords(raw: unknown): StepWords | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const { key, params } = raw as { key?: unknown; params?: unknown }
  if (typeof key !== 'string' || !(`step_${key}` in en)) return undefined
  return params && typeof params === 'object' ? { key, params: params as Record<string, string> } : { key }
}

/** The step's line. A step HQ sent no words for still names its tool, never a blank. */
export function wordsFor(step: SpokenStep): StepWords {
  return step.words ?? { key: 'used', params: { tool: step.toolName.replace(/_/g, ' ').trim() || step.toolName } }
}

export function stepText(words: StepWords): string {
  return t(`step_${words.key}` as StringKey, words.params)
}

/** The words for a running step: "Reading “Stock rules”…", not "Read “Stock rules”". */
export function liveText(words: StepWords): string {
  return t(`live_step_${words.key}` as StringKey, words.params)
}

/** Every step as a line, with a run of the same line said once ("Checked your tasks" three times reads once). */
export function stepLines(steps: SpokenStep[]): StepWords[] {
  const out: StepWords[] = []
  let last = ''
  for (const step of steps) {
    const words = wordsFor(step)
    const said = stepText(words)
    if (said !== last) out.push(words)
    last = said
  }
  return out
}
