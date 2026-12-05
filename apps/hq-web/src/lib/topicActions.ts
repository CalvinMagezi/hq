// What happens after an action on a topic: the words for it, an Undo on the toast, and the words for every refusal.
// The server answers an action with the event that undoes it (`undo_event`); a later action on the same topics makes
// that Undo answer `changed`, and a second press answers `already_undone`. Both are explained, never shown as a code.

import { t, tn } from '~/strings'
import type { StringKey } from '~/strings'
import { toastAlert, toastNotice, toastUndo } from './toast'
import { errorCode, topicsApi, type ActionResult } from './topicsApi'

const ERROR_WORDS: Record<string, StringKey> = {
  bad_name: 'topic_err_bad_name',
  bad_messages: 'topic_err_bad_messages',
  topics_off: 'topic_err_topics_off',
  unknown_topic: 'topic_err_unknown_topic',
  unknown_message: 'topic_err_unknown_message',
  same_topic: 'topic_err_same_topic',
  bad_path: 'topic_err_bad_path',
  unknown_note: 'topic_err_unknown_note',
  changed: 'topic_err_changed',
  already_undone: 'topic_err_already_undone',
}

/** The words for a refused action. A code the client does not know gets the plain line, never the code. */
export function actionWords(err: unknown): string {
  return t(ERROR_WORDS[errorCode(err)] ?? 'topic_err_generic')
}

/** An Undo that turns the server's refusals into the sentence the toast shows. */
export function undoer(eventId: number): () => Promise<unknown> {
  return async () => {
    try {
      return await topicsApi.undo(eventId)
    } catch (err) {
      // A plain Error: the toast shows its message, where an HTTP 409 would be read as "too late".
      throw new Error(actionWords(err))
    }
  }
}

/** The toast line for an action that went through, with Undo when the server gave one. Returns the toast id. */
export function announce(done: string, result: ActionResult): number {
  return result.undoEvent === undefined ? toastNotice(done) : toastUndo(done, undoer(result.undoEvent), t('topic_undone'))
}

export type ActionOutcome = { ok: true; result: ActionResult } | { ok: false; words: string }

/**
 * Runs an action and tells the person what came of it: the line with Undo, or the reason in words (kept on screen until
 * closed). `quiet` leaves the success toast to the caller, which has its own place for the line (the away card).
 */
export async function runAction(run: () => Promise<ActionResult>, done: (r: ActionResult) => string, quiet = false): Promise<ActionOutcome> {
  try {
    const result = await run()
    if (!quiet) announce(done(result), result)
    return { ok: true, result }
  } catch (err) {
    const words = actionWords(err)
    toastAlert(words)
    return { ok: false, words }
  }
}

/** The topic an action changed, by name, for its line. */
export const firstName = (r: ActionResult, fallback = ''): string => r.topics[0]?.name ?? fallback

export const foldedLine = (n: number, name: string): string => tn('topic_done_fold', n, { name })
export const movedLine = (n: number): string => tn('topic_done_move', n)

/**
 * Puts back every fold of a return with one press (the fold line on the away card). Each is its own event, so each can be
 * refused on its own: what could be undone is, and the words say when something else touched a topic since.
 * Returns whether any fold came back.
 */
export async function undoFolds(events: number[]): Promise<boolean> {
  const results = await Promise.allSettled(events.map((id) => topicsApi.undo(id)))
  const failed = results.flatMap((r) => (r.status === 'rejected' ? [r.reason] : []))
  const back = results.length - failed.length
  if (failed.length > 0) toastAlert(actionWords(failed[0]))
  if (back > 0) toastNotice(t('topic_undone'))
  return back > 0
}
