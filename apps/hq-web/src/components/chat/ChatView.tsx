import { useCallback, useEffect, useRef, useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { newClientId } from '~/lib/outbox'
import { ArrowLeft, Lock, PanelRight, Paperclip, PencilLine, Search, X } from 'lucide-react'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore, useLiveTurn, type ThreadMessage } from '~/store/threadStore'
import { useWS } from '~/context/WebSocketContext'
import { toastUndo, toastAlert, toastNotice, useToasts } from '~/lib/toast'
import { makeTaskDraft, saveReplyToVault } from '~/lib/saveReply'
import { failureLine } from '~/lib/version'
import { t, tn } from '~/strings'
import { sharedConnectionNow, useSharedConnection } from '~/lib/connection'
import { isSharedComputer } from '~/lib/sharedComputer'
import { archiveChatKey } from '~/lib/failureWords'
import { useInHub } from '~/lib/hubWindow'
import { bannerKey, savedBannerLine, sendFailureKey, stopFailureKey, stopReply } from '~/lib/chatConnection'
import { threadApi, refreshThreads, loadMessages, newThread } from '~/lib/threadApi'
import { rejectSend } from '~/lib/chatEvents'
import { answerOffer } from '~/lib/offersApi'
import { NextSteps } from './NextSteps'
import { type ChatAttachment } from '~/lib/chatUploads'
import { parseSlashCommand, isSlashInput } from './SlashCommandPalette'
import { ChatFind } from './ChatFind'
import { Panes } from '../ui/Panes'
import { ChatComposer } from './ChatComposer'
import { MessageList, isSaved } from './MessageList'
import { OutboxGroup } from './OutboxGroup'
import { useChatOutbox } from './useChatOutbox'
import { useDraft } from './draftStore'
import { NowStrip } from './NowStrip'
import { useFileDrop } from './useFileDrop'
import { useThreadSessions } from './useThreadSessions'
import { SessionsPanel, DrivingStrip } from './SessionsPanel'
import { ChatApprovals } from './ChatApprovals'
import { OfferLine } from './OfferLine'
import { ChatTitle } from './ChatTitle'
import { WorkPane } from './WorkPane'
import { WhatHqUsed } from './WhatHqUsed'
import { ShelfSheet } from './ShelfSheet'
import { NeedsYouPill } from './NeedsYouPill'
import { AwayCard } from './AwayCard'
import { awayView, readLeftAt, writeLeftAt } from '~/lib/awayCard'
import { nextStarToast, rememberStarToast } from '~/lib/starToast'
import { useWorkPane, usePane } from '~/store/workPaneStore'
import { type MadeNote } from '~/lib/replySources'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import { countRunningHelpers, resolveChatHelpers } from '~/lib/subagentHelpers'
import { useThreadHelperRuns } from '~/store/helperRunsStore'
import { paneShowsRequests, readAutoOpened, shouldAutoOpen, writeAutoOpened } from '~/lib/workPane'
import { readPaneMode } from '~/lib/paneMode'
import { useQuery } from '@tanstack/react-query'
import { fetchSettings } from '~/lib/settingsApi'
import { appVia } from '~/lib/appVia'

const FOCUS_DELAY_MS = 50
// A reply alert links here with the chat to open.
const THREAD_PARAM = 'thread'
// "Ask HQ" and a note's Ask HQ link here with their words waiting in the main chat's box.
const COMPOSE_PARAM = 'compose'
// From here the details pane is docked and always shown.
const DOCKED_QUERY = '(min-width: 1400px)'

/** A saved user message being rewritten in the composer; sending replaces it and everything after. */
interface Editing {
  messageId: string
  attachments: ChatAttachment[]
  /** The edited message's marks, kept on its replacement. */
  replyTo?: string
  offRecord?: boolean
}

/** How a message goes out beyond its words: what it answers, and whether it is off the record. */
interface SendMarks {
  replyTo?: string
  offRecord?: boolean
}

interface Props {
  /** Only the visible instance loads data, takes a pending draft and grabs focus. */
  active: boolean
  /** The chat an address names (`/chat/:id`); it opens that chat. */
  threadId?: string
}

/** The whole chat (AlignedChat): the one long chat and its details, on the shared panes. Anything earlier is found by search. */
export function ChatView({ active, threadId }: Props) {
  const navigate = useNavigate()
  const chatDraft = useHQStore((s) => s.chatDraft)
  const setChatDraft = useHQStore((s) => s.setChatDraft)
  const clearChatUnread = useHQStore((s) => s.clearChatUnread)
  const threads = useThreadStore((s) => s.threads)
  const activeThreadId = useThreadStore((s) => s.activeThreadId)
  const setActiveThread = useThreadStore((s) => s.setActiveThread)
  const messages = useThreadStore((s) => (activeThreadId ? s.threadMessages[activeThreadId] : undefined)) ?? []
  const liveTurn = useLiveTurn(activeThreadId)
  const { send, connected } = useWS()
  const connState = useSharedConnection()
  const banner = bannerKey(connState, isSharedComputer())
  const inHub = useInHub()
  const savedLine = savedBannerLine(connState, isSharedComputer(), inHub, messages.reduce<number | null>((m, x) => (m === null || x.createdAt > m ? x.createdAt : m), null))
  const outboxChat = useChatOutbox(activeThreadId)
  const waitingForOwner = useThreadStore((s) => (activeThreadId ? s.waiting[activeThreadId] === true : false))

  // The search sheet: the only way back to anything said before.
  const [findOpen, setFindOpen] = useState(false)
  // The work pane lies over the chat below 1400 px; from 1400 it sits beside it.
  const [docked, setDocked] = useState(false)
  const pane = usePane(activeThreadId)
  const panes = useWorkPane.getState
  // Which AI answers, read from the same settings the Settings page and its picker show, so the three never disagree.
  const modelName = useQuery({ queryKey: ['settings'], queryFn: fetchSettings, staleTime: 60_000, retry: false, select: (s) => s.model.active }).data
  // The reply whose "What HQ used" sheet is open.
  const [usedFor, setUsedFor] = useState<ThreadMessage | null>(null)
  // "While you were away": read once as the chat opens, then kept current as the person leaves again.
  const [away, setAway] = useState(() => ({ leftAt: readLeftAt(), now: Date.now(), cleared: false }))
  const updates = useHQStore((s) => s.notifications)
  useEffect(() => {
    const mark = () => writeLeftAt(Date.now())
    const onHide = () => {
      if (document.visibilityState === 'hidden') mark()
    }
    document.addEventListener('visibilitychange', onHide)
    window.addEventListener('pagehide', mark)
    return () => {
      document.removeEventListener('visibilitychange', onHide)
      window.removeEventListener('pagehide', mark)
      mark()
    }
  }, [])
  const awayCard = away.cleared ? null : awayView(updates, away.leftAt, away.now)
  // The Shelf, opened from the toast that follows a star.
  const [shelfOpen, setShelfOpen] = useState(false)
  const [followSignal, setFollowSignal] = useState(0)
  const [editing, setEditing] = useState<Editing | null>(null)
  // The message the next send answers (a swipe or Reply), and the off-the-record switch. Both are
  // per chat: opening another chat clears them.
  const [replyTo, setReplyTo] = useState<ThreadMessage | null>(null)
  const [offRecord, setOffRecord] = useState(false)
  const sessionsOpen = pane.open && pane.tab === 'helpers'
  const watched = useThreadSessions(activeThreadId, active, sessionsOpen)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const draft = useDraft(activeThreadId)
  const { attachments, addFiles, takeReady } = draft
  const input = draft.text
  const drop = useFileDrop(addFiles)

  const focusInput = () => setTimeout(() => inputRef.current?.focus({ preventScroll: true }), FOCUS_DELAY_MS)

  useEffect(() => {
    if (!active) return
    const linked = threadId ?? new URLSearchParams(window.location.search).get(THREAD_PARAM)
    // "Ask HQ" links here with compose=1: their words wait in the main chat's box, there is no start screen to open.
    // The router writes its search values as JSON, so the 1 may come quoted.
    const compose = !linked && new URLSearchParams(window.location.search).get(COMPOSE_PARAM)?.replace(/"/g, '') === '1'
    if (compose) {
      const url = new URL(window.location.href)
      url.searchParams.delete(COMPOSE_PARAM)
      window.history.replaceState(null, '', url.toString())
    }
    if (linked) setActiveThread(linked)
    if (linked && !threadId) {
      const url = new URL(window.location.href)
      url.searchParams.delete(THREAD_PARAM)
      window.history.replaceState(null, '', url.toString())
    }
    refreshThreads()
      .then((list) => {
        const current = useThreadStore.getState().activeThreadId
        const main = list.find((t) => t.main)?.threadId ?? null
        // A remembered chat that is gone opens the main chat (or, on an older HQ, the start screen).
        if (current && !list.some((t) => t.threadId === current)) setActiveThread(main)
        // Opening Chat with nothing chosen lands in the main chat.
        else if (!current && !linked && main) setActiveThread(main)
      })
      .catch((err) => console.warn('ChatView: failed to list threads', err))
    focusInput()
  }, [active, setActiveThread, threadId])

  useEffect(() => {
    if (!active || !activeThreadId) return
    void loadMessages(activeThreadId).catch((err) => console.warn('ChatView: failed to load messages', err))
  }, [active, activeThreadId])

  // Replies that arrived while nobody was looking stop counting once the chat is on screen.
  useEffect(() => {
    if (!active) return
    const clearIfSeen = () => {
      if (document.visibilityState === 'visible') clearChatUnread()
    }
    clearIfSeen()
    document.addEventListener('visibilitychange', clearIfSeen)
    return () => document.removeEventListener('visibilitychange', clearIfSeen)
  }, [active, clearChatUnread])

  useEffect(() => {
    setEditing(null)
    setReplyTo(null)
    setOffRecord(false)
  }, [activeThreadId])

  // Whether the pane has room beside the chat; below that it lies over it.
  useEffect(() => {
    const query = window.matchMedia(DOCKED_QUERY)
    const update = () => setDocked(query.matches)
    update()
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update)
  }, [])

  // The pane opens by itself once per chat, when a request starts waiting for the person, and only when it has room beside the chat.
  const waitingRequests = useHQStore((s) => s.pendingApprovalsCount)
  useEffect(() => {
    if (!active || !activeThreadId) return
    const opened = readAutoOpened()
    // The Settings choice: only "automatic" opens the pane by itself.
    if (readPaneMode() !== 'auto') return
    if (!shouldAutoOpen({ waiting: waitingRequests, docked, already: opened.includes(activeThreadId) })) return
    writeAutoOpened([...opened, activeThreadId])
    panes().showTab(activeThreadId, 'needs')
  }, [active, activeThreadId, waitingRequests, docked, panes])

  // A note action hands over text; append it so a half-written message survives.
  useEffect(() => {
    if (!active || !chatDraft) return
    draft.setText(input.trim() ? `${input}\n\n${chatDraft}` : chatDraft)
    setChatDraft(null)
  }, [active, chatDraft, setChatDraft])

  const openThread = (id: string) => {
    setActiveThread(id)
    setFindOpen(false)
    focusInput()
  }

  const mainThreadId = threads.find((x) => x.main)?.threadId ?? null

  const archiveThread = useCallback(async (id: string) => {
    // The main chat is never archived (HQ refuses it too): every app writes to it.
    if (useThreadStore.getState().threads.some((x) => x.threadId === id && x.main)) return
    try {
      await threadApi.archiveThread(id)
      const next = useThreadStore.getState().threads.filter((t) => t.threadId !== id)
      useThreadStore.getState().setThreads(next)
      if (useThreadStore.getState().activeThreadId === id) setActiveThread(next.find((x) => x.main)?.threadId ?? next[0]?.threadId ?? null)
      toastUndo(
        t('undo_chat_archived'),
        async () => {
          await threadApi.unarchiveThread(id)
          await refreshThreads()
        },
        t('restored_chat'),
        'undo.chat_archived',
      )
    } catch (err) {
      console.error('ChatView: failed to archive chat', err)
      toastAlert(failureLine(err, 'fail_archive_chat_newer', t(archiveChatKey(sharedConnectionNow()))))
    }
  }, [setActiveThread])

  /** There are no slash commands: `/clear` and `/topic` went with New chat. A lone word after a slash is told so; anything longer is ordinary text. */
  const runSlashCommand = (content: string): boolean => {
    const parsed = parseSlashCommand(content)
    if (!parsed) return false
    const retired = parsed.command === '/clear' || parsed.command === '/topic'
    if (retired || (parsed.args === null && /^\/[a-z]+$/.test(parsed.command))) {
      toastNotice(t('chat_slash_unknown'))
      return true
    }
    return false
  }

  /** Shows the message at once and starts the reply; the server's copy replaces it on turn_start. */
  const sendChat = (tid: string, content: string, files: ChatAttachment[], replaceFrom?: string, marks: SendMarks = {}) => {
    const store = useThreadStore.getState()
    if (replaceFrom) store.removeFrom(tid, replaceFrom)
    // `local-` marks it unsaved here; the random rest keeps two devices from ever sharing one, since HQ drops repeats.
    const clientId = `local-${newClientId()}`
    store.appendMessage(tid, {
      messageId: clientId,
      threadId: tid,
      role: 'user',
      content,
      createdAt: Date.now(),
      attachments: files.length > 0 ? files : undefined,
      replyTo: marks.replyTo,
      offRecord: marks.offRecord || undefined,
    })
    store.startTurn(tid)
    setFollowSignal((n) => n + 1)
    const sent = send({
      type: 'chat',
      content,
      thread_id: tid,
      attachments: files,
      client_id: clientId,
      replace_from: replaceFrom,
      via: appVia(),
      reply_to: marks.replyTo,
      off_record: marks.offRecord || undefined,
    })
    // The socket closed after the connected check: the message never left, so undo it instead of waiting on a reply that cannot come.
    if (!sent) rejectSend(tid, clientId, t(sendFailureKey(connState)), false)
  }

  const handleSend = async (overrideContent?: string) => {
    // With the socket down a plain message waits in the outbox; anything else waits for the socket.
    // The same wait holds while a reply runs: a plain message goes out when that reply ends.
    if ((!connected || liveTurn) && (await queueOffline(overrideContent))) return
    // A send on a closed socket is dropped, which would leave the chat stuck on "working".
    if (!connected || liveTurn || attachments.some((a) => a.status === 'uploading')) return
    const content = overrideContent ?? input.trim()
    const kept = overrideContent ? [] : editing?.attachments ?? []
    if (!content && kept.length === 0 && !attachments.some((a) => a.status === 'ready')) return
    const files = overrideContent ? [] : [...kept, ...takeReady()]
    const replaceFrom = overrideContent ? undefined : editing?.messageId
    // An edit keeps what the edited message answered and how it was sent; a new message takes the
    // composer's reply and switch.
    const marks: SendMarks = editing && !overrideContent
      ? { replyTo: editing.replyTo, offRecord: editing.offRecord }
      : { replyTo: replyTo?.messageId, offRecord }
    setEditing(null)
    setReplyTo(null)
    // Before the chat list has loaded nothing is open yet: a message still goes to the main chat, never a new one.
    let tid = activeThreadId ?? mainThreadId
    if (tid && tid !== activeThreadId) setActiveThread(tid)
    if (!tid) {
      try {
        tid = await newThread()
        setActiveThread(tid)
      } catch (err) {
        console.error('ChatView: failed to create a chat', err)
        return
      }
    }
    if (!replaceFrom && files.length === 0 && isSlashInput(content) && runSlashCommand(content)) return
    sendChat(tid, content, files, replaceFrom, marks)
  }

  /** Puts a typed message in "Waiting to send" while HQ cannot be reached. Returns whether it did. */
  const queueOffline = async (overrideContent?: string): Promise<boolean> => {
    const content = overrideContent ?? input.trim()
    if (!outboxChat.enabled || !content || editing || attachments.length > 0 || !activeThreadId) return false
    // The outbox keeps plain words only. An off-the-record message must never go out as an ordinary
    // one, so it waits in the composer instead.
    if (offRecord || replyTo) {
      if (offRecord) useHQStore.getState().setSystemNotice(t('chat_off_record_waits'))
      return offRecord
    }
    const refused = await outboxChat.queue(activeThreadId, content)
    if (refused) {
      useHQStore.getState().setSystemNotice(refused)
      return true
    }
    if (!overrideContent) draft.setText('')
    return true
  }

  const startEdit = (m: ThreadMessage) => {
    setEditing({ messageId: m.messageId, attachments: m.attachments ?? [], replyTo: m.replyTo, offRecord: m.offRecord })
    draft.setText(m.content)
    focusInput()
  }

  /** Stars or unstars a message: shown at once, put back if HQ refuses. The first few stars say where the message went. */
  const starMessage = (m: ThreadMessage) => {
    const next = !m.starred
    const store = useThreadStore.getState()
    store.patchMessage(m.threadId, m.messageId, { starred: next || undefined })
    void threadApi
      .starMessage(m.threadId, m.messageId, next)
      .then(() => {
        if (!next || !nextStarToast()) return
        rememberStarToast()
        useToasts.getState().push({
          text: t('chat_star_saved'),
          kind: 'status',
          undo: async () => {
            store.patchMessage(m.threadId, m.messageId, { starred: undefined })
            await threadApi.starMessage(m.threadId, m.messageId, false)
          },
          restored: t('chat_star_removed'),
          action: { label: t('chat_star_open_shelf'), run: () => setShelfOpen(true) },
        })
      })
      .catch(() => {
        store.patchMessage(m.threadId, m.messageId, { starred: m.starred })
        toastAlert(t('chat_star_failed'))
      })
  }

  /** Keeps a reply as a note. The toast says so, offers to open it, and Undo puts it in the Trash. */
  const saveReply = (m: ThreadMessage) => {
    void saveReplyToVault(m.content, m.messageId)
      .then(({ path, undo }) =>
        useToasts.getState().push({
          text: t('chat_saved_vault'),
          kind: 'status',
          undo,
          restored: t('chat_save_removed'),
          action: { label: t('chat_saved_open'), run: () => void navigate({ to: '/notes/$', params: { _splat: path } }) },
        }),
      )
      .catch(() => toastAlert(t('chat_save_failed')))
  }

  /** A task is HQ's to make, so the request goes in the composer for the person to read and send. */
  const makeTaskFrom = (m: ThreadMessage) => {
    draft.setText(makeTaskDraft(m.content))
    focusInput()
  }

  /** Runs the last question again: it and the reply after it are replaced. */
  const regenerate = () => {
    if (!activeThreadId || !connected || liveTurn) return
    const question = [...messages].reverse().find((m) => m.role === 'user' && isSaved(m))
    if (question) {
      sendChat(activeThreadId, question.content, question.attachments ?? [], question.messageId, {
        replyTo: question.replyTo,
        offRecord: question.offRecord,
      })
    }
  }

  /** Yes sends the offer's request, or puts it in the composer when it needs the person's words. */
  const answerOfferOn = (m: ThreadMessage, yes: boolean) => {
    const offer = m.offer
    if (!offer || !activeThreadId) return
    void answerOffer(activeThreadId, m.messageId, yes ? 'yes' : 'not_now').catch((err) =>
      console.warn('ChatView: could not record the answer to an offer', err),
    )
    if (!yes) return
    if (offer.send && connected && !liveTurn) {
      sendChat(activeThreadId, offer.reply, [])
      return
    }
    draft.setText(offer.reply)
    focusInput()
  }

  /** A quick-reply button sends its text as the reply to its card, or fills the composer on that card when the socket is busy or down. */
  const pickQuickReply = (card: ThreadMessage, text: string) => {
    if (!activeThreadId) return
    if (connected && !liveTurn) {
      sendChat(activeThreadId, text, [], undefined, { replyTo: card.messageId })
      return
    }
    setReplyTo(card)
    draft.setText(text)
    focusInput()
  }

  /** A next step sends its request, or fills the composer when the socket is busy or down. */
  const pickNextStep = (prompt: string) => {
    if (!activeThreadId) return
    if (connected && !liveTurn) {
      sendChat(activeThreadId, prompt, [])
      return
    }
    draft.setText(prompt)
    focusInput()
  }

  /** The line goes at once; the person is told whether it was scheduled. */
  const scheduleOfferOn = (m: ThreadMessage, at: number) => {
    if (!m.offer || !activeThreadId) return
    const notice = useHQStore.getState().setSystemNotice
    void answerOffer(activeThreadId, m.messageId, 'scheduled', at)
      .then(() => notice(t('chat_offer_scheduled')))
      .catch((err) => {
        console.warn('ChatView: could not schedule an offer', err)
        notice(t('chat_offer_schedule_failed'))
      })
  }

  const handleStop = () => {
    if (!activeThreadId) return
    void stopReply(activeThreadId, send, threadApi.stopThread).then((ok) => {
      if (!ok) useHQStore.getState().setSystemNotice(t(stopFailureKey(connState)))
    })
  }

  /** The person names the chat. It shows at once; if HQ refuses, the old name comes back. */
  const renameChat = (next: string) => {
    if (!activeThreadId) return
    const id = activeThreadId
    const before = threads.find((x) => x.threadId === id)?.title
    useThreadStore.getState().updateThread(id, { title: next })
    threadApi.renameThread(id, next).catch(() => {
      if (before !== undefined) useThreadStore.getState().updateThread(id, { title: before })
      toastAlert(t('chat_rename_failed'))
    })
  }

  /** The person closes the chat off from memory, or opens it again. It shows at once; if HQ refuses, it goes back. */
  const togglePrivate = () => {
    if (!activeThreadId) return
    const id = activeThreadId
    const thread = threads.find((x) => x.threadId === id)
    const before = thread?.private === true
    useThreadStore.getState().updateThread(id, { private: !before })
    threadApi.setPrivate(id, !before).catch(() => {
      useThreadStore.getState().updateThread(id, { private: before })
      toastAlert(t('chat_private_failed'))
    })
  }

  /** A made note opens in a Peek over the chat; "Never" in Settings opens it as a page in the Vault instead. */
  const openMade = (note: MadeNote) => {
    if (readPaneMode() === 'never') void navigate({ to: '/notes/$', params: { _splat: note.path } })
    else useVaultNoteStore.getState().openNote(note.path)
  }
  const allAssistantSteps = [
    ...messages.flatMap((m) => (m.role === 'assistant' ? (m.toolSteps ?? []) : [])),
    ...(liveTurn?.toolSteps ?? []),
  ]
  const { runs: helperRuns } = useThreadHelperRuns(activeThreadId, connected)
  const chatHelpers = resolveChatHelpers(helperRuns, allAssistantSteps)
  const runningHelpersCount = countRunningHelpers(chatHelpers)

  /** The last saved message of mine goes back in the box to be changed and sent again. */
  const editLast = () => {
    const mine = [...messages].reverse().find((m) => m.role === 'user' && isSaved(m))
    if (mine && !liveTurn) startEdit(mine)
  }

  // Keys for the whole chat: the pane and the last reply.
  useEffect(() => {
    if (!active) return
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey
      if (mod && !e.shiftKey && !e.altKey && e.key === '.') {
        e.preventDefault()
        if (activeThreadId) panes().toggle(activeThreadId)
        return
      }
      if (mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c') {
        const reply = [...useThreadStore.getState().threadMessages[activeThreadId ?? ''] ?? []].reverse().find((m) => m.role === 'assistant')
        // Selected text keeps the browser's own copy.
        if (reply && !window.getSelection()?.toString()) {
          e.preventDefault()
          void navigator.clipboard.writeText(reply.content)
        }
        return
      }
    }
    // The desktop app's menu sends this for Work pane, since its key never reaches the page.
    const onTogglePane = () => {
      if (activeThreadId) panes().toggle(activeThreadId)
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('hq:toggle-pane', onTogglePane)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('hq:toggle-pane', onTogglePane)
    }
  })

  const activeThread = threads.find((t) => t.threadId === activeThreadId)

  const title = activeThread?.title ?? t('chat_new_chat')
  // An earlier chat is open (from a search result or an alert): the main chat is one tap back, and it cannot be archived or made Private from here.
  const inEarlierChat = !!activeThread && !activeThread.main && mainThreadId !== null
  const isPrivate = activeThread?.private === true
  // The one slot above the box: an approval wins it, then an offer. Nothing offers anything while a reply streams.
  const offerOn = !liveTurn && messages.length > 0 && messages[messages.length - 1].offer ? messages[messages.length - 1] : null
  const last = messages.length > 0 ? messages[messages.length - 1] : null
  const stepsOn = !liveTurn && last?.role === 'assistant' && !offerOn ? last.nextSteps : undefined
  const slotSteps = stepsOn ? <NextSteps steps={stepsOn} onPick={(step) => pickNextStep(step.prompt)} /> : null
  const slotOffer = offerOn?.offer ? (
    <OfferLine offer={offerOn.offer} onAnswer={(yes) => answerOfferOn(offerOn, yes)} onSchedule={(at) => scheduleOfferOn(offerOn, at)} />
  ) : (
    slotSteps
  )
  // Nothing else wants the slot and the person is not typing or waiting on a reply: what is pending, if anything.
  const slotNow = (
    <NowStrip idle={!liveTurn && connected && input.trim().length === 0 && !stepsOn} onPick={pickNextStep} />
  )
  const detail = (
    <div className="hq-chat-detail" {...drop.handlers}>
      {drop.dragging && (
        <div className="hq-chat-drop" aria-hidden="true">
          <Paperclip className="a-ic" />
          <b>{t('chat_drop_title')}</b>
          <span className="a-body-sm a-muted">{t('chat_drop_line')}</span>
        </div>
      )}
      <div className="a-pane-head">
        <ChatTitle title={title} onRename={activeThreadId ? renameChat : undefined} />
        {modelName && (
          <Link to="/settings" className="hq-chat-model a-muted a-body-sm" title={t('settings_which_ai')}>
            {modelName}
          </Link>
        )}
        {activeThreadId && waitingRequests > 0 && <NeedsYouPill count={waitingRequests} open={paneShowsRequests(pane)} onOpen={() => panes().showTab(activeThreadId, 'needs')} />}
        <button type="button" className="a-ib sm" aria-label={t('chat_find_title')} title={t('chat_find_title')} onClick={() => setFindOpen(true)}>
          <Search className="a-ic sm" aria-hidden="true" />
        </button>
        {activeThread && !activeThread.main && (
          <button
            type="button"
            className="a-ib sm"
            aria-label={t('chat_private_label')}
            aria-pressed={isPrivate}
            title={t('chat_private_label')}
            onClick={togglePrivate}
          >
            <Lock className="a-ic sm" aria-hidden="true" />
          </button>
        )}
        <button
          type="button"
          className="a-ib sm"
          aria-label={t('chat_pane_toggle')}
          aria-pressed={pane.open}
          aria-controls="hq-pane-panel"
          disabled={!activeThreadId}
          onClick={() => activeThreadId && panes().toggle(activeThreadId)}
        >
          <PanelRight className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      {inEarlierChat && (
        <div className="a-stale" role="status" data-testid="chat-earlier-bar">
          <span>{t('chat_earlier_bar')}</span>
          <button type="button" className="a-btn quiet compact" onClick={() => mainThreadId && openThread(mainThreadId)}>
            <ArrowLeft className="a-ic sm" aria-hidden="true" />
            {t('chat_back_to_main')}
          </button>
        </div>
      )}
      {isPrivate && (
        <p className="a-body-sm a-muted" role="status" data-testid="chat-private-note">
          {t('chat_private_note')}
        </p>
      )}
      {awayCard && (
        <AwayCard
          view={awayCard}
          onSeeAll={() => activeThreadId && panes().showTab(activeThreadId, 'activity')}
          onClear={() => {
            writeLeftAt(Date.now())
            setAway((a) => ({ ...a, cleared: true }))
          }}
        />
      )}
      <DrivingStrip sessions={watched.sessions} onOpen={() => activeThreadId && panes().showTab(activeThreadId, 'helpers')} />

      <MessageList
        threadId={activeThreadId}
        messages={messages}
        followSignal={followSignal}
        onEdit={startEdit}
        onRegenerate={regenerate}
        onSave={saveReply}
        onMakeTask={makeTaskFrom}
        onPick={(text) => draft.setText(text)}
        onStop={handleStop}
        onOpenUsed={setUsedFor}
        onOpenMade={openMade}
        onReply={(m) => {
          setReplyTo(m)
          focusInput()
        }}
        onStar={starMessage}
        onQuickReply={pickQuickReply}
        onQuickOther={(card) => {
          setReplyTo(card)
          focusInput()
        }}
      />

      {!liveTurn && runningHelpersCount > 0 && (
        <p className="hq-live" role="status">
          <span className="a-spin" aria-hidden="true" />
          <span className="hq-live-text">{tn('chat_live_helpers_working', runningHelpersCount)}</span>
        </p>
      )}

      <ChatApprovals
        threadId={activeThreadId}
        sessionIds={watched.sessions.map((s) => s.id)}
        waiting={waitingForOwner}
        onKeepGoing={() => void handleSend(t('chat_keep_going'))}
        otherwise={slotOffer ?? slotNow}
      />

      <OutboxGroup
        entries={outboxChat.entries}
        state={outboxChat.state}
        inHub={inHub}
        sending={outboxChat.sending}
        behindReply={!!liveTurn}
        textOf={(e) => (e.payload as { content: string }).content}
        onRemove={(id) => void outboxChat.remove(id)}
        onSendNow={(id) => void outboxChat.sendNow(id)}
      />

      {banner && (
        <div role="status" className="a-stale">
          <span>
            {t(banner)}
            {savedLine && <span className="hq-block">{savedLine}</span>}
          </span>
        </div>
      )}

      {editing && (
        <div className="a-stale">
          <PencilLine className="a-ic sm" aria-hidden="true" />
          <span>
            {t('chat_editing')}. {t('chat_editing_line')}
          </span>
          <button
            type="button"
            className="a-btn quiet compact"
            onClick={() => {
              setEditing(null)
              draft.setText('')
            }}
          >
            <X className="a-ic sm" aria-hidden="true" />
            {t('chat_stop_editing')}
          </button>
        </div>
      )}

      <ChatComposer
        ref={inputRef}
        value={input}
        onChange={draft.setText}
        onSend={(content) => void handleSend(content)}
        onStop={handleStop}
        onEditLast={editLast}
        running={!!liveTurn}
        canQueue={outboxChat.enabled && !!activeThreadId && !editing && !replyTo && !offRecord}
        replyTo={replyTo ? { role: replyTo.role, text: replyTo.content } : null}
        onCancelReply={() => setReplyTo(null)}
        offRecord={offRecord}
        onToggleOffRecord={() => setOffRecord(!offRecord)}
        attachments={attachments}
        onAddFiles={addFiles}
        onRemoveAttachment={draft.removeAttachment}
        onRetryAttachment={draft.retryAttachment}
        connected={connected}
        hasKeptFiles={(editing?.attachments.length ?? 0) > 0}
      />
    </div>
  )

  const side = activeThreadId ? (
    <WorkPane
      pane={pane}
      onTab={(tab) => panes().showTab(activeThreadId, tab)}
      onClose={() => panes().close(activeThreadId)}
      chatHelpers={chatHelpers}
      helpers={
        <SessionsPanel
          sessions={watched.sessions}
          busy={watched.busy}
          onDrive={(id, drive) => void watched.setDrive(id, drive)}
          onUnwatch={(id) => void watched.unwatch(id)}
          onArchive={inEarlierChat ? () => void archiveThread(activeThreadId) : undefined}
          threadId={activeThreadId}
        />
      }
    />
  ) : undefined

  return (
    <>
      <Panes
        detail={detail}
        detailLabel={title}
        side={pane.open ? side : undefined}
        sideLabel={t('chat_pane_toggle')}
        showDetail
        sideOpen={pane.open}
        className="hq-chat-panes"
      />
      {findOpen && <ChatFind onClose={() => setFindOpen(false)} onOpenChat={openThread} />}
      {shelfOpen && <ShelfSheet initialTab="saved" onClose={() => setShelfOpen(false)} onOpenChat={(id) => { setShelfOpen(false); openThread(id) }} />}
      {usedFor && <WhatHqUsed steps={usedFor.toolSteps ?? []} credits={usedFor.stepCredits} onClose={() => setUsedFor(null)} />}
    </>
  )
}
