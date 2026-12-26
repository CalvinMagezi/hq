// The structured question HQ asks the owner (`ask_owner`): the shapes the server sends on an Inbox item's
// `metadata.ask`, the draft the owner builds on the card, and the answer sent back. All of it is plain data so
// the rules (what is preselected, when Send is ready, what goes out) are tested without a browser.

import { hqJson } from './hqAuth'
import type { NotificationItem } from './notificationsApi'

/** How far an answer reaches: R0 is easy to undo, R3 changes security. */
export type AskRisk = 'R0' | 'R1' | 'R2' | 'R3'
export type AskUrgency = 'now' | 'today' | 'whenever'
export type AskStatus = 'pending' | 'parked' | 'answered' | 'declined' | 'snoozed' | 'expired'

/** The apps show at most this many questions on a card; the server holds HQ to the same limit. */
export const WEB_MAX_QUESTIONS = 4

export interface AskOption {
  id: string
  label: string
  /** HQ's pick: preselected, with a star. */
  recommended?: boolean
  description?: string
  /** One line on what happens if this is picked. */
  consequence?: string
}

export interface AskQuestion {
  id: string
  /** A short tag (up to 12 characters) above the question. */
  header: string
  question: string
  /** True when more than one option may be picked. */
  multi?: boolean
  options: AskOption[]
}

/** What the owner answered for one question: picked option ids, and the words typed under Other. */
export interface AskAnswer {
  options: string[]
  other: string | null
}

export type AskAnswers = Record<string, AskAnswer>

export interface AskMeta {
  ask_id: string
  title: string
  context?: string
  urgency?: AskUrgency
  risk?: AskRisk
  task_id?: string | null
  initiative_id?: string | null
  /** HQ's own confidence in its recommended pick, 0 to 1. */
  confidence?: number | null
  status?: AskStatus
  /** Epoch seconds when a snoozed ask comes back. */
  snoozed_until?: number | null
  questions: AskQuestion[]
  /** Present once answered, so a card read later shows what was chosen. */
  answers?: AskAnswers | null
  /** A sign-in HQ is driving that waits for the owner's phone; `number` is what to type into the authenticator app. */
  sign_in?: { site: string; number?: string | null } | null
  /** Set only for a one-question, single-choice ask at low risk: the two buttons a lock screen may carry. */
  quick?: AskQuick | null
}

/** What a notification button can answer with no card: one question, its top two options, recommended first. */
export interface AskQuick {
  question_id: string
  options: { id: string; label: string }[]
}

/** The ask an Inbox item carries, or null for any other item. */
export function askOf(n: Pick<NotificationItem, 'metadata'>): AskMeta | null {
  const a = n.metadata.ask
  return a && typeof a.ask_id === 'string' && Array.isArray(a.questions) ? a : null
}

/** An ask nobody has answered yet, which is the only kind a card can answer. */
export function openAsk(n: Pick<NotificationItem, 'metadata' | 'state'>): AskMeta | null {
  const a = askOf(n)
  if (!a || n.state !== 'pending') return null
  return a.status === 'answered' || a.status === 'declined' || a.status === 'expired' ? null : a
}

/** What the owner has picked so far on one question. */
export interface AskPick {
  picked: string[]
  /** Other is chosen: its text field is open. */
  other: boolean
  text: string
}

export type AskDraft = Record<string, AskPick>

/** The card as first shown: HQ's recommended option picked (every recommended one for a multi question). */
export function initialDraft(ask: Pick<AskMeta, 'questions'>): AskDraft {
  const draft: AskDraft = {}
  for (const q of ask.questions) {
    const recommended = q.options.filter((o) => o.recommended).map((o) => o.id)
    draft[q.id] = { picked: q.multi ? recommended : recommended.slice(0, 1), other: false, text: '' }
  }
  return draft
}

/** Taps an option. A single question swaps the pick (and closes Other); a multi question toggles it. */
export function pickOption(draft: AskDraft, q: Pick<AskQuestion, 'id' | 'multi'>, optionId: string): AskDraft {
  const cur = draft[q.id] ?? { picked: [], other: false, text: '' }
  if (!q.multi) return { ...draft, [q.id]: { picked: [optionId], other: false, text: cur.text } }
  const has = cur.picked.includes(optionId)
  const picked = has ? cur.picked.filter((id) => id !== optionId) : [...cur.picked, optionId]
  return { ...draft, [q.id]: { ...cur, picked } }
}

/** Taps Other. A single question drops its picked option; a multi question keeps them and toggles the field. */
export function pickOther(draft: AskDraft, q: Pick<AskQuestion, 'id' | 'multi'>): AskDraft {
  const cur = draft[q.id] ?? { picked: [], other: false, text: '' }
  if (!q.multi) return { ...draft, [q.id]: { picked: [], other: true, text: cur.text } }
  return { ...draft, [q.id]: { ...cur, other: !cur.other } }
}

export function typeOther(draft: AskDraft, qid: string, text: string): AskDraft {
  const cur = draft[qid] ?? { picked: [], other: true, text: '' }
  return { ...draft, [qid]: { ...cur, other: true, text } }
}

/** Every question has a pick, or Other with something typed. */
export function readyToSend(ask: Pick<AskMeta, 'questions'>, draft: AskDraft): boolean {
  return ask.questions.every((q) => {
    const p = draft[q.id]
    if (!p) return false
    return p.picked.length > 0 || (p.other && p.text.trim().length > 0)
  })
}

/** The answer as sent: option ids, and the owner's own words under Other, untouched but for the edges. */
export function buildAnswers(ask: Pick<AskMeta, 'questions'>, draft: AskDraft): AskAnswers {
  const out: AskAnswers = {}
  for (const q of ask.questions) {
    const p = draft[q.id]
    const text = p?.other ? p.text.trim() : ''
    out[q.id] = { options: p?.picked ?? [], other: text.length > 0 ? text : null }
  }
  return out
}

/** The label of what was answered, for the receipt line: option labels and the typed words, joined. */
export function answerWords(ask: Pick<AskMeta, 'questions'>, answers: AskAnswers): string {
  const parts: string[] = []
  for (const q of ask.questions) {
    const a = answers[q.id]
    if (!a) continue
    for (const id of a.options) {
      const label = q.options.find((o) => o.id === id)?.label
      if (label) parts.push(label)
    }
    if (a.other) parts.push(a.other)
  }
  return parts.join(', ')
}

/**
 * What the server says back to an answer. `send` is a sentence the owner's own chat message must carry (an answer
 * that starts work, like the night ask, does it by saying so in the chat); `refused` is the server's plain words when
 * the answer was kept but the thing it asked for was not done.
 */
export interface AnswerResult {
  ok: boolean
  status?: AskStatus
  send?: string | null
  refused?: string | null
}

/** Sends the answer. 409 means it was answered or lapsed elsewhere first. */
export function answerAsk(askId: string, answers: AskAnswers): Promise<AnswerResult> {
  return hqJson(`/api/asks/${encodeURIComponent(askId)}/answer`, 'POST', { answers })
}

/** The ask comes back after this long (the server's default is 4 hours, its longest is a day). */
export const SNOOZE_MINUTES = 240

/** Not now: the ask stays open and returns later instead of being answered. */
export function snoozeAsk(askId: string, minutes: number = SNOOZE_MINUTES): Promise<{ ok: boolean; status?: AskStatus; snoozed_until?: number }> {
  return hqJson(`/api/asks/${encodeURIComponent(askId)}/snooze`, 'POST', { minutes })
}
