import { formatCredits, totalCredits, type StepCredit } from './stepCredits'
import { sourcesOf, type ReplySource, type StepLike } from './replySources'

export interface UsedStep extends StepLike {
  durationMs?: number
}

export interface WhatUsed {
  /** Notes HQ opened, in the order it reached them. */
  notes: ReplySource[]
  /** Web pages and files, in the order it reached them. */
  others: ReplySource[]
  /** The reply in numbers: how many steps it took, how long they ran, what it cost. A part with nothing to say is null. */
  steps: number
  seconds: number | null
  cost: string | null
}

/** What a finished reply used: its notes, its other sources, and its steps, seconds and cost, from what the thread already holds. */
export function whatUsed(steps: UsedStep[], credits?: StepCredit[]): WhatUsed {
  const sources = sourcesOf(steps)
  const ms = steps.reduce((sum, s) => sum + (s.durationMs ?? 0), 0)
  const total = totalCredits(credits)
  return {
    notes: sources.filter((s) => s.kind === 'note'),
    others: sources.filter((s) => s.kind !== 'note'),
    steps: steps.length,
    seconds: ms > 0 ? Math.max(1, Math.round(ms / 1000)) : null,
    cost: total === null ? null : formatCredits(total),
  }
}

/** Whether a reply has anything to show behind "What HQ used": a source, or at least a step. */
export function hasWhatUsed(steps: UsedStep[] | undefined): boolean {
  return (steps?.length ?? 0) > 0
}
