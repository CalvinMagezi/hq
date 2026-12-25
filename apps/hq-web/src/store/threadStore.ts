import type { ChangedNotes } from '~/lib/turnUndo'
import type { StreamMark } from '~/lib/streams'
import type { StepWords } from '~/lib/stepText'
import { create } from 'zustand'
import { createJSONStorage, persist, type PersistStorage } from 'zustand/middleware'
import { idbStateStorage } from '~/lib/offlineCache'
import type { ChatAttachment } from '~/lib/chatUploads'
import type { DriverMeta } from '~/lib/sessionsApi'
import { firstUnclaimedStep, type StepCredit } from '~/lib/stepCredits'
import type { AdviceRecord, PendingAdvice } from '~/lib/advice'
import type { ReplyFile } from '~/lib/replyFiles'
import type { RecordedVia } from '~/lib/threadApi'
import type { NoticeMeta, WorkStamp } from '~/lib/workStamp'
import type { TopicRef } from '~/lib/topicRef'
import type { TopicCard } from '~/lib/topicCards'
import type { QuickKind } from '~/lib/quickReplies'

// What survives on the device for instant chat loads: recent threads and their latest messages.
const SAVED_THREADS = 20
const SAVED_MESSAGES_PER_THREAD = 50

export interface ToolStep {
  toolCallId: string
  toolName: string
  status: 'running' | 'done'
  startedAt: number
  durationMs?: number
  progressMessages: string[]
  inputArgs?: Record<string, unknown>
  /** HQ's plain line for this call. */
  words?: StepWords
  resultOutput?: string
}

export interface Thread {
  threadId: string
  title: string
  status: 'active' | 'archived'
  createdAt: number
  updatedAt: number
  lastMessagePreview?: string
  unreadCount: number
  /** The owner closed this chat off from memory: nothing is brought up in it and nothing is learned from it. */
  private?: boolean
  /** The one chat every app, Telegram and Discord append to. Listed first, opened by default. */
  main?: boolean
}

export interface NextStep {
  label: string
  prompt: string
}

/** One thing HQ offers to do under a reply, chosen on this device; the model never sees it. */
export interface ChatOffer {
  kind: string
  /** The line under the reply, in the catalog's words. */
  line: string
  /** What Yes sends, or puts in the composer when `send` is false. */
  reply: string
  send: boolean
}

export interface ThreadMessage {
  messageId: string
  threadId: string
  role: 'user' | 'assistant'
  content: string
  createdAt: number
  toolSteps?: ToolStep[]
  stepCredits?: StepCredit[]
  /** Second opinions this reply asked for (`meta.advice`). */
  advice?: AdviceRecord[]
  reasoning?: string
  attachments?: ChatAttachment[]
  /** The user stopped this reply part way; what streamed before the stop was kept. */
  stopped?: boolean
  /** Posted by HQ for a watched coding-agent session, not in answer to the user. */
  driver?: DriverMeta
  /** Asked by voice: HQ quotes these words when it asks permission. */
  spoken?: boolean
  /** Asked by an outside MCP client (hq_ask) rather than typed here: the name it gave itself. */
  viaMcp?: string
  offer?: ChatOffer
  /** Two to four next steps HQ chose on this device from what the reply did; a tap sends the request. */
  nextSteps?: NextStep[]
  /** Two or three answers this card offers as buttons, chosen at the source (`meta.quick_replies`); a tap sends that text as the reply to this card. */
  quickReplies?: string[]
  /** What those buttons are (`meta.quick_kind`); absent on a card from before kinds, which is a question. */
  quickKind?: QuickKind
  /** The settings cards this reply shows, by id (`meta.settings_cards`); HQ describes each card when it is drawn. */
  settingsCards?: string[]
  /** Outside-text source that tainted this reply (`meta.taint`), when non-null. */
  taint?: string
  /** Files this reply made, checked by the server. */
  files?: ReplyFile[]
  /** The notes HQ remembered and showed the model for this reply, by number. */
  recalled?: number[]
  /** Where it was written, when that was not the web app: the phone, desktop, Telegram, Discord or the terminal. */
  recordedVia?: RecordedVia
  /** The message this one answers, by id. */
  replyTo?: string
  /** Sent while HQ was working: `waiting` until HQ takes it into the reply at its next step, then `used` until that reply ends. */
  steering?: 'waiting' | 'used'
  /** Starred by the owner: on the Shelf's Saved list. */
  starred?: boolean
  /** Sent off the record (or HQ's reply to one): never in memory, summaries, search or the Shelf. */
  offRecord?: boolean
  /** The piece of work that wrote this line (`meta.work`): rows group by it. */
  work?: WorkStamp
  /** An owner-facing line, never shown to the model: drawn without footers. */
  notice?: NoticeMeta
  /** The job beside the chat this message started, or the answer came from (`meta.stream`). */
  stream?: StreamMark
  /** Topics this reply drew on: drawn as "From <topic>" chips. */
  fromTopics?: TopicRef[]
  /** What HQ changed in the notes while answering: the line with the one Undo. */
  changedNotes?: ChangedNotes
  /** The owner's message this reply answered: what the "HQ saved" line asks about. */
  turn?: string
  /** HQ's offer to fold messages into a topic, on the message that makes it. */
  foldOffer?: { name: string; messageIds: string[] }
  /** What HQ passed to topics in this reply, or offers to. A card it cannot read is null and keeps its place. */
  topicCards?: (TopicCard | null)[]
  /** The topic this line reports on. */
  reportsOn?: TopicRef
}

/** A reply still streaming in one chat. Every chat has its own, so several run at once. */
interface LiveTurn {
  content: string
  reasoning: string
  toolSteps: ToolStep[]
  stepCredits: StepCredit[]
  /** Second opinions being asked for right now, and the ones already back. */
  advisorsPending: PendingAdvice[]
  advice: AdviceRecord[]
  /** The socket fell behind and skipped events, so this text has holes until the saved reply replaces it. */
  gap?: boolean
  /** When this device first saw the turn running; the live line counts seconds from here. */
  startedAt?: number
}

// A long tool run reports progress for as long as it runs; only the newest lines are ever shown.
const MAX_PROGRESS_MESSAGES = 20

const EMPTY_TURN: LiveTurn = { content: '', reasoning: '', toolSteps: [], stepCredits: [], advisorsPending: [], advice: [] }
const freshTurn = (): LiveTurn => ({ ...EMPTY_TURN, startedAt: Date.now() })

interface ThreadState {
  threads: Thread[]
  /** HQ has answered with the chat list since this page opened; not saved. */
  listed: boolean
  activeThreadId: string | null
  threadMessages: Record<string, ThreadMessage[]>
  /** In-flight turns keyed by thread id; a key's presence means that chat is running. */
  live: Record<string, LiveTurn>
  /** Chats whose oldest loaded message is not their first, so a page more can be fetched. */
  olderAvailable: Record<string, boolean>

  setThreads: (threads: Thread[]) => void
  setActiveThread: (threadId: string | null) => void
  addThread: (thread: Thread) => void
  updateThread: (threadId: string, updates: Partial<Thread>) => void
  setThreadMessages: (threadId: string, messages: ThreadMessage[]) => void
  appendMessage: (threadId: string, message: ThreadMessage) => void
  /** Put the server's newest page in place, keeping older pages already loaded when they join up. */
  mergeLatest: (threadId: string, latest: ThreadMessage[], pageWasFull: boolean) => void
  prependMessages: (threadId: string, older: ThreadMessage[], more: boolean) => void
  /** Drop a message and everything after it (an edit or a regenerate replaces them). */
  removeFrom: (threadId: string, messageId: string) => void
  /** Changes one saved message in place, such as its star. */
  patchMessage: (threadId: string, messageId: string, patch: Partial<ThreadMessage>) => void

  startTurn: (threadId: string) => void
  /** Chats whose last turn ended while HQ waits for the owner's yes. */
  waiting: Record<string, boolean>
  setWaitingForOwner: (threadId: string, waiting: boolean) => void
  /** Match live turns to the server's running list; returns chats that finished while we weren't listening. */
  syncRunning: (threadIds: string[]) => string[]
  appendContent: (threadId: string, delta: string) => void
  /** Replace the words a running reply shows (a reconnect brings what it wrote so far). */
  setLiveContent: (threadId: string, content: string) => void
  appendReasoning: (threadId: string, delta: string) => void
  /** Flag every running reply as incomplete after the socket skipped events. */
  markGap: () => void
  startToolStep: (threadId: string, toolCallId: string, toolName: string, inputArgs?: Record<string, unknown>, words?: StepWords) => void
  updateToolStepProgress: (threadId: string, toolCallId: string, message: string) => void
  endToolStep: (threadId: string, toolCallId?: string, resultOutput?: string) => void
  addStepCredit: (threadId: string, turn: number, delta: number | null) => void
  startAdvice: (threadId: string, pending: PendingAdvice) => void
  endAdvice: (threadId: string, advice: AdviceRecord) => void
  /**
   * Move a finished turn into the thread's messages, under the server's id when
   * it sent one, and count it unread unless someone saw it arrive. Returns the
   * reply text, or null when the turn left nothing to keep.
   */
  finalizeTurn: (threadId: string, opts: { messageId?: string; seen: boolean; stopped?: boolean }) => string | null
  /** The server saved a user message: swap it in for the local copy with `clientId`, or add it (another device sent it). */
  confirmUserMessage: (threadId: string, message: ThreadMessage, clientId?: string, steering?: 'used') => void
}

function finishSteps(steps: ToolStep[]): ToolStep[] {
  return steps.map((step) =>
    step.status === 'running' ? { ...step, status: 'done' as const, durationMs: Date.now() - step.startedAt } : step
  )
}

/**
 * Sorts threads with latest meaningful activity first, with deterministic tie-breaking:
 * 0. the main chat first
 * 1. `updatedAt` descending (latest activity)
 * 2. `createdAt` descending (newest thread)
 * 3. `threadId` descending (stable deterministic tie-break matching backend SQL)
 */
function sortThreads(threads: Thread[]): Thread[] {
  return [...threads].sort((a, b) => {
    // The main chat stays on top; the others are the earlier chats, newest first.
    if (a.main !== b.main) return a.main ? -1 : 1
    if (b.updatedAt !== a.updatedAt) {
      return b.updatedAt - a.updatedAt
    }
    if (b.createdAt !== a.createdAt) {
      return b.createdAt - a.createdAt
    }
    return b.threadId.localeCompare(a.threadId)
  })
}

type Saved = Pick<ThreadState, 'threads' | 'activeThreadId' | 'threadMessages'>

/** Whether two saved copies hold the very same chats and messages (compared by identity, not by text). */
export function sameSaved(a: Saved, b: Saved): boolean {
  if (a.activeThreadId !== b.activeThreadId || a.threads.length !== b.threads.length) return false
  if (a.threads.some((t, i) => t !== b.threads[i])) return false
  const keys = Object.keys(a.threadMessages)
  if (keys.length !== Object.keys(b.threadMessages).length) return false
  return keys.every((k) => {
    const x = a.threadMessages[k]
    const y = b.threadMessages[k]
    return !!y && x.length === y.length && x.every((m, i) => m === y[i])
  })
}

/**
 * The store writes itself to IndexedDB on every change, and a streaming reply changes it about every
 * 60 ms. Nothing that is kept moves while one streams, so a write that would save the same chats and
 * messages is skipped: no serialising the saved chats, no database write, per token.
 */
function savedOnChange(): PersistStorage<Saved> | undefined {
  const base = createJSONStorage<Saved>(() => idbStateStorage)
  if (!base) return undefined
  let last: Saved | null = null
  return {
    getItem: (name) => base.getItem(name),
    setItem: (name, value) => {
      if (last && sameSaved(last, value.state)) return
      last = value.state
      return base.setItem(name, value)
    },
    removeItem: (name) => {
      last = null
      return base.removeItem(name)
    },
  }
}

export const useThreadStore = create<ThreadState>()(
  persist(
    (set, get) => {
      const patchLive = (threadId: string, patch: (turn: LiveTurn) => Partial<LiveTurn>) =>
        set((s) => {
          const turn = s.live[threadId] ?? freshTurn()
          return { live: { ...s.live, [threadId]: { ...turn, ...patch(turn) } } }
        })

      return {
        threads: [],
        listed: false,
        activeThreadId: null,
        threadMessages: {},
        live: {},
        olderAvailable: {},

        setThreads: (threads) => set({ threads: sortThreads(threads), listed: true }),
        setActiveThread: (threadId) =>
          set((s) => ({
            activeThreadId: threadId,
            threads: s.threads.map((t) => (t.threadId === threadId ? { ...t, unreadCount: 0 } : t)),
          })),
        addThread: (thread) =>
          set((s) => ({
            threads: sortThreads([thread, ...s.threads.filter((t) => t.threadId !== thread.threadId)]),
          })),
        updateThread: (threadId, updates) =>
          set((s) => ({
            threads: sortThreads(s.threads.map((t) => (t.threadId === threadId ? { ...t, ...updates } : t))),
          })),
        setThreadMessages: (threadId, messages) =>
          set((s) => ({ threadMessages: { ...s.threadMessages, [threadId]: messages } })),
        mergeLatest: (threadId, latest, pageWasFull) =>
          set((s) => {
            const current = s.threadMessages[threadId] ?? []
            // A short page is the whole history, so nothing loaded before it can still exist.
            const join = pageWasFull && latest.length > 0 ? current.findIndex((m) => m.messageId === latest[0].messageId) : -1
            const kept = join > 0 ? current.slice(0, join) : []
            const olderLoaded = kept.length > 0 ? s.olderAvailable[threadId] ?? false : pageWasFull
            return {
              threadMessages: { ...s.threadMessages, [threadId]: [...kept, ...latest] },
              olderAvailable: { ...s.olderAvailable, [threadId]: olderLoaded },
            }
          }),
        prependMessages: (threadId, older, more) =>
          set((s) => {
            const current = s.threadMessages[threadId] ?? []
            const known = new Set(current.map((m) => m.messageId))
            const fresh = older.filter((m) => !known.has(m.messageId))
            return {
              threadMessages: { ...s.threadMessages, [threadId]: [...fresh, ...current] },
              olderAvailable: { ...s.olderAvailable, [threadId]: more },
            }
          }),
        patchMessage: (threadId, messageId, patch) =>
          set((s) => {
            const current = s.threadMessages[threadId]
            if (!current?.some((m) => m.messageId === messageId)) return {}
            return {
              threadMessages: {
                ...s.threadMessages,
                [threadId]: current.map((m) => (m.messageId === messageId ? { ...m, ...patch } : m)),
              },
            }
          }),
        removeFrom: (threadId, messageId) =>
          set((s) => {
            const current = s.threadMessages[threadId] ?? []
            const at = current.findIndex((m) => m.messageId === messageId)
            if (at < 0) return {}
            return { threadMessages: { ...s.threadMessages, [threadId]: current.slice(0, at) } }
          }),
        appendMessage: (threadId, message) =>
          set((s) => {
            const preview = message.content.length > 80 ? `${message.content.slice(0, 80)}...` : message.content
            const threads = s.threads.map((t) =>
              t.threadId === threadId
                ? {
                    ...t,
                    updatedAt: Math.max(t.updatedAt, message.createdAt || Date.now()),
                    lastMessagePreview: preview || t.lastMessagePreview,
                  }
                : t
            )
            return {
              threads: sortThreads(threads),
              threadMessages: {
                ...s.threadMessages,
                [threadId]: [...(s.threadMessages[threadId] ?? []), message],
              },
            }
          }),

        waiting: {},
        setWaitingForOwner: (threadId, waiting) => set((s) => (!!s.waiting[threadId] === waiting ? s : { waiting: { ...s.waiting, [threadId]: waiting } })),
        startTurn: (threadId) => patchLive(threadId, () => ({})),
        syncRunning: (threadIds) => {
          const current = get().live
          const finished = Object.keys(current).filter((id) => !threadIds.includes(id))
          const live: Record<string, LiveTurn> = {}
          for (const id of threadIds) live[id] = current[id] ?? freshTurn()
          set({ live })
          return finished
        },
        setLiveContent: (threadId, content) => patchLive(threadId, () => ({ content, gap: undefined })),
        appendContent: (threadId, delta) => patchLive(threadId, (t) => ({ content: t.content + delta })),
        appendReasoning: (threadId, delta) => patchLive(threadId, (t) => ({ reasoning: t.reasoning + delta })),
        markGap: () => set((s) => ({ live: Object.fromEntries(Object.entries(s.live).map(([id, t]) => [id, { ...t, gap: true }])) })),
        startToolStep: (threadId, toolCallId, toolName, inputArgs, words) =>
          patchLive(threadId, (t) => ({
            // A repeated id (a resend after a reconnect, or the start that follows a prepared step) must not
            // add a second row with the same key; it only supplies the arguments the first one lacked.
            toolSteps: t.toolSteps.some((step) => step.toolCallId === toolCallId)
              ? t.toolSteps.map((step) => (step.toolCallId === toolCallId && !step.inputArgs && inputArgs ? { ...step, inputArgs, words: words ?? step.words } : step))
              : [...t.toolSteps, {
                  toolCallId, toolName, status: 'running', startedAt: Date.now(), progressMessages: [], inputArgs, words,
                }],
          })),
        updateToolStepProgress: (threadId, toolCallId, message) =>
          patchLive(threadId, (t) => ({
            toolSteps: t.toolSteps.map((step) =>
              step.toolCallId === toolCallId
                ? { ...step, progressMessages: [...step.progressMessages, message].slice(-MAX_PROGRESS_MESSAGES) }
                : step
            ),
          })),
        endToolStep: (threadId, toolCallId, resultOutput) =>
          patchLive(threadId, (t) => ({
            toolSteps: toolCallId
              ? t.toolSteps.map((step) =>
                  step.toolCallId === toolCallId
                    ? { ...step, status: 'done' as const, durationMs: Date.now() - step.startedAt, resultOutput: resultOutput ?? step.resultOutput }
                    : step
                )
              : finishSteps(t.toolSteps),
          })),
        addStepCredit: (threadId, turn, delta) =>
          patchLive(threadId, (t) => ({
            stepCredits: [
              ...t.stepCredits,
              {
                turn,
                delta,
                toolCallId: firstUnclaimedStep(t.toolSteps.map((s) => s.toolCallId), t.stepCredits),
                stepsSeen: t.toolSteps.length,
              },
            ],
          })),
        startAdvice: (threadId, pending) =>
          patchLive(threadId, (t) => ({ advisorsPending: [...t.advisorsPending.filter((p) => p.callId !== pending.callId), pending] })),
        endAdvice: (threadId, advice) =>
          patchLive(threadId, (t) => ({
            advisorsPending: t.advisorsPending.filter((p) => p.callId !== advice.callId),
            advice: [...t.advice.filter((a) => a.callId !== advice.callId), advice],
          })),
        finalizeTurn: (threadId, { messageId, seen, stopped }) => {
          const turn = get().live[threadId]
          set((s) => {
            const { [threadId]: _done, ...live } = s.live
            return { live }
          })
          if (!turn || (!turn.content.trim() && !turn.reasoning.trim() && turn.toolSteps.length === 0)) return null
          get().appendMessage(threadId, {
            messageId: messageId ?? `streamed-${Date.now()}`,
            threadId,
            role: 'assistant',
            content: turn.content,
            createdAt: Date.now(),
            toolSteps: turn.toolSteps.length > 0 ? finishSteps(turn.toolSteps) : undefined,
            stepCredits: turn.stepCredits.length > 0 ? turn.stepCredits : undefined,
            advice: turn.advice.length > 0 ? turn.advice : undefined,
            reasoning: turn.reasoning.trim() ? turn.reasoning : undefined,
            stopped: stopped || undefined,
          })
          const preview = turn.content.length > 80 ? `${turn.content.slice(0, 80)}...` : turn.content
          set((s) => ({
            threads: sortThreads(
              s.threads.map((t) =>
                t.threadId === threadId
                  ? {
                      ...t,
                      updatedAt: Date.now(),
                      lastMessagePreview: preview || t.lastMessagePreview,
                      unreadCount: seen && s.activeThreadId === threadId ? 0 : t.unreadCount + 1,
                    }
                  : t
              )
            ),
          }))
          return turn.content
        },
        confirmUserMessage: (threadId, message, clientId, steering) =>
          set((s) => {
            const list = s.threadMessages[threadId] ?? []
            if (list.some((m) => m.messageId === message.messageId)) return {}
            const local = clientId ? list.findIndex((m) => m.messageId === clientId) : -1
            const next = local >= 0 ? list.map((m, i) => (i === local ? { ...m, messageId: message.messageId, steering } : m)) : [...list, { ...message, steering }]
            const preview = message.content.length > 80 ? `${message.content.slice(0, 80)}...` : message.content
            const threads = s.threads.map((t) =>
              t.threadId === threadId
                ? {
                    ...t,
                    updatedAt: Math.max(t.updatedAt, message.createdAt || Date.now()),
                    lastMessagePreview: preview || t.lastMessagePreview,
                  }
                : t
            )
            return {
              threads: sortThreads(threads),
              threadMessages: { ...s.threadMessages, [threadId]: next },
            }
          }),
      }
    },
    {
      name: 'hq-thread-store',
      storage: savedOnChange(),
      partialize: (s) => {
        const sorted = sortThreads(s.threads)
        const recent = sorted.slice(0, SAVED_THREADS)
        const threadMessages: Record<string, ThreadMessage[]> = {}
        // A Private chat's messages are never kept on the device: HQ marks them no-store for the same reason.
        for (const t of recent) {
          if (t.private) continue
          const msgs = s.threadMessages[t.threadId]
          if (msgs?.length) threadMessages[t.threadId] = msgs.slice(-SAVED_MESSAGES_PER_THREAD)
        }
        return { threads: sorted, activeThreadId: s.activeThreadId, threadMessages }
      },
      merge: (persisted, current) => {
        const p = (persisted ?? {}) as Partial<ThreadState>
        // The server's data can land before the async cache read; the cache must never replace it.
        const threads = sortThreads(current.threads.length ? current.threads : (p.threads ?? []))
        const threadMessages = { ...(p.threadMessages ?? {}), ...current.threadMessages }
        const activeThreadId = current.activeThreadId ?? p.activeThreadId ?? null
        return { ...current, ...p, threads, threadMessages, activeThreadId }
      },
    }
  )
)

/** The in-flight turn for one chat, or undefined when it is idle. It changes on every streamed token. */
export const useLiveTurn = (threadId: string | null | undefined) =>
  useThreadStore((s) => (threadId ? s.live[threadId] : undefined))

// What the rest of a chat page needs to know about a streaming reply changes far less often than its text.
// Reading these instead of `useLiveTurn` keeps the message list and the composer from redrawing per token.

/** Whether a reply is streaming into this chat. Flips when it starts and when it ends. */
export const useLiveRunning = (threadId: string | null | undefined): boolean =>
  useThreadStore((s) => (threadId ? s.live[threadId] !== undefined : false))

/** The streaming reply's tool steps; the same array until a step starts, ends or reports. */
export const useLiveSteps = (threadId: string | null | undefined): ToolStep[] | undefined =>
  useThreadStore((s) => (threadId ? s.live[threadId]?.toolSteps : undefined))
