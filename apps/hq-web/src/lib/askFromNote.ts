// "Ask HQ" from a note: the question goes to the main chat as an ordinary message that names the note, and the note shows
// HQ's answer as a card with a way into the chat. The chat stays the one place a conversation lives.

import { create } from 'zustand'
import { newClientId } from '~/lib/outbox'
import { appVia } from '~/lib/appVia'
import { refreshThreads } from '~/lib/threadApi'
import { useThreadStore, type ThreadMessage } from '~/store/threadStore'

/** The message the chat receives: the note named in backticks, as the chat already writes a note reference, then the words. */
export function askText(path: string, words: string): string {
  return `\`${path}\`\n\n${words.trim()}`
}

export interface NoteAsk {
  /** What was sent, so the question can be found again among the thread's messages. */
  text: string
  /** The words the person typed, shown on the card. */
  words: string
  threadId: string
  sentAt: number
}

// A server timestamp can run a little behind this device's clock.
const CLOCK_SLACK_MS = 60_000

export interface AskState {
  /** HQ has not finished: its words so far, or none yet. */
  working: boolean
  /** The reply once it is saved, or what HQ has written so far. */
  reply: string
}

/** Where an ask stands, read from the thread's messages and the turn running in it. */
export function askState(ask: NoteAsk, messages: ThreadMessage[], liveContent: string | null): AskState {
  let at = -1
  messages.forEach((m, i) => {
    if (m.role === 'user' && m.content === ask.text && m.createdAt >= ask.sentAt - CLOCK_SLACK_MS) at = i
  })
  const answer = at === -1 ? undefined : messages.slice(at + 1).find((m) => m.role === 'assistant')
  if (answer) return { working: false, reply: answer.content }
  return { working: true, reply: liveContent ?? '' }
}

/** The first lines of a reply for the card; the whole of it is in the chat. */
export function cardLines(reply: string, max = 6): { lines: string[]; more: boolean } {
  const all = reply.split('\n').map((l) => l.trimEnd()).filter((l, i, a) => l !== '' || (i > 0 && a[i - 1] !== ''))
  return { lines: all.slice(0, max), more: all.length > max }
}

interface AskStore {
  byNote: Record<string, NoteAsk>
  set: (path: string, ask: NoteAsk) => void
  clear: (path: string) => void
}

/** The ask each note is showing; it survives leaving the note and coming back. */
export const useNoteAsks = create<AskStore>((set) => ({
  byNote: {},
  set: (path, ask) => set((s) => ({ byNote: { ...s.byNote, [path]: ask } })),
  clear: (path) =>
    set((s) => {
      const { [path]: _gone, ...rest } = s.byNote
      return { byNote: rest }
    }),
}))

type Send = (frame: Record<string, unknown>) => boolean

/** The main chat's id, loading the chat list first when nothing has loaded it yet. */
async function mainThread(): Promise<string | null> {
  const known = useThreadStore.getState().threads.find((x) => x.main)?.threadId
  if (known) return known
  const loaded = await refreshThreads()
  return loaded.find((x) => x.main)?.threadId ?? null
}

/** Sends the question to the main chat and starts the card. Returns false when it could not leave, so the words can stay in the field. */
export async function askFromNote(send: Send, path: string, words: string): Promise<boolean> {
  const tid = await mainThread()
  if (!tid) return false
  const text = askText(path, words)
  const store = useThreadStore.getState()
  // `local-` marks it unsaved here; the server's copy replaces it on turn_start.
  const clientId = `local-${newClientId()}`
  store.appendMessage(tid, { messageId: clientId, threadId: tid, role: 'user', content: text, createdAt: Date.now() })
  store.startTurn(tid)
  const sent = send({ type: 'chat', content: text, thread_id: tid, attachments: [], client_id: clientId, via: appVia() })
  if (!sent) {
    store.removeFrom(tid, clientId)
    return false
  }
  useNoteAsks.getState().set(path, { text, words: words.trim(), threadId: tid, sentAt: Date.now() })
  return true
}
