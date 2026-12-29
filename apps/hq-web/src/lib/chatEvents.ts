import { toStepWords } from '~/lib/stepText'
import { rejectionWords } from './topicEdit'
import { useHQStore } from '~/store/hqStore'
import { useHelperRunsStore } from '~/store/helperRunsStore'
import { useThreadStore } from '~/store/threadStore'
import { isHelperRun, type HelperRunState } from './helperRunsApi'
import { loadMessages, parseToolArgs, refreshThreads, toRecordedVia, toThreadMessage, type ApiMessage } from './threadApi'
import { chatOnScreen } from './replyAlerts'
import { restoreDraft } from '~/components/chat/draftStore'
import { toStreamMark } from './streams'
import { noteLocked } from './unlockToken'
import { toAdvice } from './advice'
import { SERVER_FRAME_TYPES, type ServerFrame } from '~/gen/serverFrames.gen'

type ChatEvent = Record<string, unknown>

/** Frames the socket context handles itself. */
type ElsewhereType = 'reply_notice' | 'sessions:sync'
type ChatFrame = Exclude<ServerFrame, { type: ElsewhereType }>

const ELSEWHERE: readonly ElsewhereType[] = ['reply_notice', 'sessions:sync']
const CHAT_EVENTS: ReadonlySet<string> = new Set(SERVER_FRAME_TYPES.filter((t) => !(ELSEWHERE as readonly string[]).includes(t)))

const str = (v: unknown) => (typeof v === 'string' ? v : undefined)

// Tokens arrive far faster than a screen needs them; each store write re-renders the chat and re-parses the reply.
const DELTA_FLUSH_MS = 60
const DELTA_FLUSH_MAX_MS = 300

/**
 * How long tokens wait before they are shown. Redrawing a reply takes longer the longer it is (about 40 ms for
 * 12,000 characters on a slow laptop), so a long one is written less often and the page stays free to scroll.
 */
export function flushDelayMs(replyChars: number): number {
  return Math.min(DELTA_FLUSH_MAX_MS, Math.max(DELTA_FLUSH_MS, Math.round(replyChars / 100)))
}
const pending = new Map<string, { content: string; reasoning: string }>()
let flushTimer: ReturnType<typeof setTimeout> | null = null
let fallbackIds = 0

/** Writes every buffered delta to the store. Any other event calls this first so order is kept. */
export function flushPendingDeltas() {
  if (flushTimer) clearTimeout(flushTimer)
  flushTimer = null
  const store = useThreadStore.getState()
  for (const [tid, buffered] of pending) {
    if (buffered.content) store.appendContent(tid, buffered.content)
    if (buffered.reasoning) store.appendReasoning(tid, buffered.reasoning)
  }
  pending.clear()
}

function queueDelta(tid: string, field: 'content' | 'reasoning', delta: string) {
  const buffered = pending.get(tid) ?? { content: '', reasoning: '' }
  buffered[field] += delta
  pending.set(tid, buffered)
  flushTimer ??= setTimeout(flushPendingDeltas, flushDelayMs(useThreadStore.getState().live[tid]?.content.length ?? 0))
}

/**
 * Applies one chat event from the socket to the thread store. Returns false
 * for anything that is not a chat event, so the caller can handle it.
 * Events carry their chat's id, so every chat streams on its own.
 */
export function handleChatEvent(msg: ChatEvent): boolean {
  const type = str(msg.type)
  if (!type || !CHAT_EVENTS.has(type)) return false
  // The fields are the server's (`hq_core::frames`); reads below still cope with an older server.
  const frame = msg as unknown as ChatFrame
  if (frame.type === 'stream_lag') {
    onStreamLag()
    return true
  }
  const store = useThreadStore.getState()
  const tid = str(frame.thread_id) ?? store.activeThreadId
  if (!tid) return true
  if (frame.type === 'text_delta' || frame.type === 'reasoning_delta') {
    queueDelta(tid, frame.type === 'text_delta' ? 'content' : 'reasoning', str(frame.content) ?? '')
    return true
  }
  flushPendingDeltas()
  try {
    applyEvent(frame, tid)
  } catch (err) {
    console.error(`chatEvents: could not apply a ${type} event`, err)
    if (type === 'turn_end') dropLiveTurn(tid)
    useHQStore.getState().setSystemNotice('A chat update could not be read. Reload the chat if it looks wrong.')
  }
  return true
}

/** The server says this socket skipped events: mark replies as incomplete and reload from the saved copies. */
function onStreamLag() {
  flushPendingDeltas()
  useThreadStore.getState().markGap()
  void refreshThreads().catch((err) => console.warn('chatEvents: could not resync after lag', err))
}

/** A turn that cannot be finalized must still stop looking busy; the saved copy is reloaded. */
function dropLiveTurn(tid: string) {
  useThreadStore.setState((s) => {
    const { [tid]: _dropped, ...live } = s.live
    return { live }
  })
  void loadMessages(tid).catch(() => {})
}

function applyEvent(frame: Exclude<ChatFrame, { type: 'stream_lag' | 'text_delta' | 'reasoning_delta' }>, tid: string) {
  const store = useThreadStore.getState()

  // A chat started on another device is new to this one until the list reloads.
  const unknownThread = !store.threads.some((t) => t.threadId === tid)
  if ((frame.type === 'turn_start' || frame.type === 'thread_title' || frame.type === 'relay_message') && unknownThread) void refreshThreads().catch(() => {})

  switch (frame.type) {
    case 'turn_start': {
      const saved = frame.user_message as ApiMessage | undefined
      const replaced = str(frame.replace_from)
      // An edit or regenerate from any tab replaced these; the sender already dropped them.
      if (replaced) store.removeFrom(tid, replaced)
      store.setWaitingForOwner(tid, false)
      try {
        if (saved) store.confirmUserMessage(tid, toThreadMessage({ ...saved, recorded_via: saved.recorded_via ?? str(frame.recorded_via) }), str(frame.client_id))
      } finally {
        // A saved message that cannot be read must not keep the reply from showing as running.
        store.startTurn(tid)
      }
      break
    }
    case 'stream_update': {
      // A job beside the chat started, moved on or ended. The reply running here goes on streaming.
      const asked = frame.user_message as ApiMessage | undefined
      if (asked) store.confirmUserMessage(tid, toThreadMessage(asked), str(frame.client_id))
      const mark = toStreamMark({ thread_id: frame.stream_thread_id, title: frame.title, status: frame.status })
      const at = str(frame.message_id)
      // The frame does not say who started the job, the saved message does.
      const was = useThreadStore.getState().threadMessages[tid]?.find((m) => m.messageId === at)?.stream
      if (mark && at) store.patchMessage(tid, at, { stream: was?.started ? { ...mark, started: true } : mark })
      const answer = frame.reply as ApiMessage | undefined
      if (answer) {
        store.confirmUserMessage(tid, toThreadMessage(answer))
        const hq = useHQStore.getState()
        // A job that has only just started has nothing to read yet.
        if (!toStreamMark(answer.meta?.stream)?.started && !chatOnScreen(hq.globalChatOpen)) hq.bumpChatUnread()
      }
      break
    }
    case 'error':
      store.appendContent(tid, `\n\n**Error:** ${str(frame.content) ?? 'unknown'}\n\n`)
      break
    case 'turn_end':
      finishTurn(tid, str(frame.message_id), frame.stopped === true)
      store.setWaitingForOwner(tid, frame.waiting_for_owner === true)
      break
    case 'thread_title':
      store.updateThread(tid, { title: str(frame.title) ?? '' })
      break
    case 'message_starred': {
      const id = str(frame.message_id)
      if (id) store.patchMessage(tid, id, { starred: typeof frame.starred_at === 'string' || undefined })
      break
    }
    case 'thread_private':
      store.updateThread(tid, { private: frame.private === true })
      break
    case 'tool_preparing': {
      // The model is still writing this call's arguments, which can take minutes for a long document.
      const callId = str(frame.tool_call_id)
      if (callId) store.startToolStep(tid, callId, str(frame.tool_name) ?? 'tool', undefined, toStepWords(frame.step))
      break
    }
    case 'tool_start':
      store.startToolStep(
        tid,
        str(frame.tool_call_id) ?? `call-${Date.now()}-${fallbackIds++}`,
        str(frame.tool_name) ?? 'tool',
        parseToolArgs(str(frame.args)),
        toStepWords(frame.step),
      )
      break
    case 'tool_progress': {
      const callId = str(frame.tool_call_id)
      if (callId) store.updateToolStepProgress(tid, callId, str(frame.message) ?? '')
      break
    }
    case 'tool_end': {
      store.endToolStep(tid, str(frame.tool_call_id), str(frame.result))
      if (Array.isArray(frame.helpers)) {
        const runs = frame.helpers.filter(isHelperRun)
        if (runs.length > 0) useHelperRunsStore.getState().upsertRuns(tid, runs)
      }
      break
    }
    case 'subagent_start':
      if (isHelperRun(frame.run)) useHelperRunsStore.getState().upsertRun(tid, frame.run)
      break
    case 'subagent_end': {
      if (isHelperRun(frame.run)) {
        useHelperRunsStore.getState().upsertRun(tid, frame.run)
      } else {
        const runId = str(frame.run_id)
        const state = str(frame.state) as HelperRunState | undefined
        if (runId && state) useHelperRunsStore.getState().settleRun(tid, runId, state)
      }
      break
    }
    case 'step_credits':
      store.addStepCredit(tid, typeof frame.turn === 'number' ? frame.turn : 0, typeof frame.delta === 'number' ? frame.delta : null)
      break
    case 'advisor_start': {
      const callId = str(frame.call_id)
      if (callId) store.startAdvice(tid, { callId, advisor: str(frame.advisor) ?? '', lens: str(frame.lens) ?? '' })
      break
    }
    case 'advisor_end': {
      // Named one by one, so a field the server renames stops this building.
      const advice = toAdvice({
        call_id: frame.call_id,
        advisor: frame.advisor,
        family: frame.family,
        lens: frame.lens,
        verdict: frame.verdict,
        headline: frame.headline,
        points: frame.points,
        blind_spots: frame.blind_spots,
        duration_ms: frame.duration_ms,
      })
      if (advice) store.endAdvice(tid, advice)
      break
    }
    case 'reply_so_far':
      // The answer to a resume: what the reply wrote while this page was away, or its end.
      if (frame.running === true) {
        store.startTurn(tid)
        store.setLiveContent(tid, str(frame.content) ?? '')
      } else {
        finishTurn(tid, str(frame.message_id), false)
      }
      break
    case 'steer_accepted': {
      // A message sent while HQ works: HQ holds it and uses it at its next step. It shows now, marked as waiting.
      const clientId = str(frame.client_id)
      if (!clientId) break
      const list = store.threadMessages[tid] ?? []
      if (list.some((m) => m.messageId === clientId)) store.patchMessage(tid, clientId, { steering: 'waiting' })
      else
        store.appendMessage(tid, {
          messageId: clientId,
          threadId: tid,
          role: 'user',
          content: str(frame.content) ?? '',
          createdAt: Date.now(),
          recordedVia: toRecordedVia(str(frame.recorded_via)),
          steering: 'waiting',
        })
      break
    }
    case 'steer_applied': {
      // HQ took it into the reply it is writing: the saved copy replaces the waiting one, and the reply goes on streaming.
      const saved = frame.user_message as ApiMessage | undefined
      if (saved) store.confirmUserMessage(tid, toThreadMessage({ ...saved, recorded_via: saved.recorded_via ?? str(frame.recorded_via) }), str(frame.client_id), 'used')
      break
    }
    case 'chat_duplicate':
      // HQ already had this message (a resend from the outbox): show its saved copy, not a second one.
      void loadMessages(tid).catch(() => {})
      break
    case 'chat_rejected':
      rejectSend(tid, str(frame.client_id), rejectionWords(str(frame.reason) ?? 'The message was not sent'), frame.running === true)
      // A Private chat while the app is locked: the message waits as a draft behind the PIN.
      if (frame.locked === true) noteLocked()
      break
    case 'relay_message': {
      const role = str(frame.role) ?? 'assistant'
      const content = str(frame.content) ?? ''
      const createdAt = typeof frame.created_at === 'string' ? new Date(frame.created_at).getTime() : Date.now()
      store.appendMessage(tid, {
        messageId: str(frame.message_id) ?? `relay-${Date.now()}`,
        threadId: tid,
        role: role as 'user' | 'assistant',
        content,
        createdAt,
        recordedVia: toRecordedVia(str(frame.recorded_via)),
      })
      break
    }
    default: {
      // A frame the server added and this switch does not handle stops the type check here.
      const unhandled: never = frame
      console.warn('chatEvents: unhandled frame', unhandled)
    }
  }
}

/**
 * The server refused a send (say, another tab started a reply first). Every
 * tab hears it; only the one holding the local copy acts. That copy goes and
 * its text is back in the composer if the composer is still empty.
 */
export function rejectSend(tid: string, clientId: string | undefined, reason: string, running: boolean) {
  const store = useThreadStore.getState()
  const local = clientId ? store.threadMessages[tid]?.find((m) => m.messageId === clientId) : undefined
  if (!local || !clientId) return
  store.removeFrom(tid, clientId)
  // The optimistic turn is empty; ending it saves nothing. A reply that really is running keeps streaming.
  if (!running) store.finalizeTurn(tid, { seen: true })
  restoreDraft(tid, local.content)
  // An edit already dropped the messages it would replace; the server still has them.
  void loadMessages(tid).catch(() => {})
  useHQStore.getState().setSystemNotice(reason)
}

/** Saves the reply into the chat, and counts it when nobody is looking. Whether it also alerts is
 * the server's call (a `reply_notice` frame): only a reply to the owner does, never a helper's turn. */
function finishTurn(tid: string, messageId: string | undefined, stopped: boolean) {
  const hq = useHQStore.getState()
  const seen = chatOnScreen(hq.globalChatOpen)
  const reply = useThreadStore.getState().finalizeTurn(tid, { messageId, seen, stopped })
  // A socket that dropped mid-reply (a phone in the background) missed some
  // deltas; the server's saved copy is whole, so it replaces the local one.
  void loadMessages(tid).catch(() => {})
  if (seen || reply === null || stopped) return
  hq.bumpChatUnread()
}
