import { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Link } from '@tanstack/react-router'
import { ArrowLeft, Lock, PanelRight, Paperclip, PencilLine, Search, X } from 'lucide-react'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore, useLiveRunning, useLiveSteps, type ThreadMessage } from '~/store/threadStore'
import { useWS } from '~/context/WebSocketContext'
import { t, tn } from '~/strings'
import { useSharedConnection } from '~/lib/connection'
import { isSharedComputer } from '~/lib/sharedComputer'
import { useInHub } from '~/lib/hubWindow'
import { bannerKey, savedBannerLine } from '~/lib/chatConnection'
import { NextSteps } from './NextSteps'
import { ChatFind } from './ChatFind'
import { Panes } from '../ui/Panes'
import { ChatComposer } from './ChatComposer'
import { MessageList } from './MessageList'
import { OutboxGroup } from './OutboxGroup'
import { useChatOutbox } from './useChatOutbox'
import { useDraft } from './draftStore'
import { NowStrip } from './NowStrip'
import { BriefStrip } from './BriefStrip'
import { useFileDrop } from './useFileDrop'
import { useThreadSessions } from './useThreadSessions'
import { SessionsPanel, DrivingStrip } from './SessionsPanel'
import { ChatApprovals } from './ChatApprovals'
import { OfferLine } from './OfferLine'
import { ChatTitle } from './ChatTitle'
import { WorkPane } from './WorkPane'
import { WhatHqUsed } from './WhatHqUsed'
import { ShelfSheet } from './ShelfSheet'
import { useSkipPermissions } from '~/lib/useSkipPermissions'
import { SkipPermissionsButton, SkipPermissionsSheet } from './SkipPermissions'
import { WalkAwayStrip, useWalkAway } from './WalkAway'
import { NeedsYouPill } from './NeedsYouPill'
import { AwayCard } from './AwayCard'
import { countRunningHelpers, resolveChatHelpers } from '~/lib/subagentHelpers'
import { useThreadHelperRuns } from '~/store/helperRunsStore'
import { paneShowsRequests } from '~/lib/workPane'
import { useQuery } from '@tanstack/react-query'
import { fetchSettings } from '~/lib/settingsApi'
import { FOCUS_DELAY_MS, type Editing } from './chatViewTypes'
import { caretToEndOfKeptDraft } from './caret'
import { useAwayCard } from './useAwayCard'
import { sessionWorkInfo } from '~/lib/workRows'
import { TopicsUiContext } from './TopicsContext'
import { FoldBar } from './FoldPicker'
import { EditImpactNote } from './EditImpactNote'
import { FoldSuggestion } from './FoldSuggestion'
import { useEditGuard } from './useEditGuard'
import { lookupMessages } from '~/lib/topicsFeed'
import { useTopicsChat } from './useTopicsChat'
import { useOpenTopicFromRoute } from './useOpenTopicFromRoute'
import { TopicPane } from './TopicPane'
import { StreamPane } from './StreamPane'
import { useStreamView } from '~/lib/streams'
import { newestSaved } from './useTopicsFeed'
import { useChatOpen } from './useChatOpen'
import { loadMessages } from '~/lib/threadApi'
import { useChatPane } from './useChatPane'
import { useChatSend } from './useChatSend'
import { useChatPicks } from './useChatPicks'
import { useChatActions } from './useChatActions'
import { usePolled } from '~/components/sessions/usePolled'
import { globalSessionsApi } from '~/lib/sessionsApi'
import { useTopBarSlot } from '~/lib/topBarSlot'
import { useOpening } from '~/lib/useOpening'

const DESK_POLL_MS = 10_000
const DESK_EVENTS = ['helpers:change', 'sessions:sync'] as const

interface Props {
  /** Only the visible instance loads data, takes a pending draft and grabs focus. */
  active: boolean
  /** The chat an address names (`/chat/:id`); it opens that chat. */
  threadId?: string
  /** A topic to open beside the chat, from a link in the Vault. */
  openTopic?: { id: string; at?: string }
}

/**
 * The whole chat (AlignedChat): the one long chat and its details, on the shared panes. Anything earlier is found by search.
 * The behaviour lives in the hooks beside this file (open, pane, send, picks, actions, away card); this file holds the state
 * they share and the layout.
 */
export function ChatView({ active, threadId, openTopic }: Props) {
  const chatDraft = useHQStore((s) => s.chatDraft)
  const setChatDraft = useHQStore((s) => s.setChatDraft)
  const threads = useThreadStore((s) => s.threads)
  const activeThreadId = useThreadStore((s) => s.activeThreadId)
  const setActiveThread = useThreadStore((s) => s.setActiveThread)
  const messages = useThreadStore((s) => (activeThreadId ? s.threadMessages[activeThreadId] : undefined)) ?? []
  // Whether a reply is streaming, not the reply: this page must not redraw on every token.
  const liveTurn = useLiveRunning(activeThreadId)
  const liveSteps = useLiveSteps(activeThreadId)
  const { send, connected } = useWS()
  const connState = useSharedConnection()
  const opening = useOpening()
  const banner = opening && connState === 'reconnecting' ? null : bannerKey(connState, isSharedComputer(), liveTurn)
  const inHub = useInHub()
  const savedLine = savedBannerLine(connState, isSharedComputer(), inHub, messages.reduce<number | null>((m, x) => (m === null || x.createdAt > m ? x.createdAt : m), null))
  const outboxChat = useChatOutbox(activeThreadId)
  const waitingForOwner = useThreadStore((s) => (activeThreadId ? s.waiting[activeThreadId] === true : false))

  // The search sheet: the only way back to anything said before.
  const [findOpen, setFindOpen] = useState(false)
  const { pane, panes, waitingRequests } = useChatPane(active, activeThreadId, () => setFindOpen(true))
  const topBarSlot = useTopBarSlot()
  // Which AI answers, read from the same settings the Settings page and its picker show, so the three never disagree.
  const modelName = useQuery({ queryKey: ['settings'], queryFn: fetchSettings, staleTime: 60_000, retry: false, select: (s) => s.model.active }).data
  // The reply whose "What HQ used" sheet is open.
  const [usedFor, setUsedFor] = useState<ThreadMessage | null>(null)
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
  const desks = usePolled('chat-desks', () => globalSessionsApi.list({ status: 'running' }), DESK_POLL_MS, active && sessionsOpen, true, DESK_EVENTS)
  const runningDesks = useMemo(() => (desks.data ?? []).filter((s) => s.status === 'running' && !s.archived), [desks.data])
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const draft = useDraft(activeThreadId)
  const { attachments, addFiles } = draft
  const input = draft.text
  const drop = useFileDrop(addFiles)

  // A draft kept from before (another place, a reload) opens with the caret at its start: put it at the end.
  const focusInput = () =>
    setTimeout(() => {
      inputRef.current?.focus({ preventScroll: true })
      caretToEndOfKeptDraft(inputRef.current)
    }, FOCUS_DELAY_MS)

  const loading = useChatOpen(active, threadId, activeThreadId, focusInput)

  useEffect(() => {
    setEditing(null)
    setReplyTo(null)
    setOffRecord(false)
  }, [activeThreadId])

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
  // Topics: the main chat drawn as cards and messages, when the owner has them on and the server speaks the contract.
  const topics = useTopicsChat(active, activeThreadId, !!activeThreadId && activeThreadId === mainThreadId, messages)
  useOpenTopicFromRoute(topics.on, openTopic?.id, openTopic?.at, topics.open)
  const { card: awayCard, clear: clearAway, foldsUndone } = useAwayCard(topics.list?.feed.items)

  // While the main chat replies, a send starts its own job unless the owner says it is for this one. A
  // reply that is asking for something gets the answer by default.
  const [busyChoice, setBusyChoice] = useState<'new' | 'add' | null>(null)
  useEffect(() => {
    if (!liveTurn) setBusyChoice(null)
  }, [liveTurn])
  const busy =
    liveTurn && activeThreadId && activeThreadId === mainThreadId && !editing && !offRecord ? (busyChoice ?? (waitingRequests > 0 ? 'add' : 'new')) : undefined
  const streamOpen = useStreamView((s) => s.opened)
  const closeStream = useStreamView((s) => s.close)
  // Its state moves on while the pane is open: read it from the card's message.
  const streamMark = useMemo(
    () => (streamOpen ? ([...messages].reverse().find((m) => m.stream?.threadId === streamOpen.threadId)?.stream ?? streamOpen) : null),
    [streamOpen, messages],
  )

  const guard = useEditGuard(topics.on, activeThreadId)
  const { sendChat, handleSend, startEdit, regenerate, handleStop, handleSendNow, editLast } = useChatSend({
    activeThreadId,
    mainThreadId,
    setActiveThread,
    messages,
    liveTurn,
    beside: busy === 'new',
    connected,
    connState,
    send,
    draft,
    outboxChat,
    editing,
    setEditing,
    replyTo,
    setReplyTo,
    offRecord,
    setFollowSignal,
    focusInput,
    guard,
  })
  const { answerOfferOn, pickQuickReply, pickNextStep, scheduleOfferOn } = useChatPicks({
    activeThreadId,
    liveTurn,
    connected,
    draft,
    outboxChat,
    offRecord,
    sendChat,
    setReplyTo,
    focusInput,
  })
  const { starMessage, saveReply, makeTaskFrom, scrubMessage, togglePrivate, openMade } = useChatActions({
    activeThreadId,
    setShelfOpen,
    draft,
    focusInput,
  })

  const allAssistantSteps = useMemo(
    () => [...messages.flatMap((m) => (m.role === 'assistant' ? (m.toolSteps ?? []) : [])), ...(liveSteps ?? [])],
    [messages, liveSteps],
  )
  const { runs: helperRuns } = useThreadHelperRuns(activeThreadId, connected)
  const chatHelpers = resolveChatHelpers(helperRuns, allAssistantSteps)
  const runningHelpersCount = countRunningHelpers(chatHelpers)

  const walk = useWalkAway(connected)
  const skip = useSkipPermissions(connected)
  const [skipOpen, setSkipOpen] = useState(false)
  const skipButton = (
    <SkipPermissionsButton
      skip={skip}
      onClick={() => {
        skip.clearFailed()
        setSkipOpen(true)
      }}
    />
  )

  const stopEditing = () => {
    draft.setText(editing?.typed ?? '')
    setEditing(null)
  }
  const activeThread = threads.find((t) => t.threadId === activeThreadId)
  const topicOpen = !!topics.opened
  const renderedMessages = useMemo(
    () => (topics.list ? lookupMessages(topics.list.feed.items, topics.list.tail) : messages),
    [messages, topics.list],
  )
  const reviewedThrough = useMemo(() => newestSaved(renderedMessages), [renderedMessages])

  const title = activeThread?.title ?? t('chat_new_chat')
  // An earlier chat is open (from a search result or an alert): the main chat is one tap back, and it cannot be made Private from here.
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
  // HQ's offer to fold messages into a topic (only with topics on): it takes the slot while it is the newest thing said.
  const slotFold = topics.on && !liveTurn && last?.foldOffer ? <FoldSuggestion key={last.messageId} offer={last.foldOffer} onDone={() => void topics.refresh()} /> : null
  // Nothing else wants the slot and the person is not typing or waiting on a reply: what is pending, if anything.
  const slotNow = (
    <NowStrip idle={!liveTurn && connected && input.trim().length === 0 && !stepsOn} onPick={pickNextStep} />
  )
  // A live brief takes the slot and the Now strip steps back; with none, the strip is drawn as before.
  const slotBrief = (
    <BriefStrip idle={!liveTurn && connected && input.trim().length === 0 && !stepsOn} onSend={pickNextStep} fallback={slotNow} />
  )
  const narrowHeaderActions = (
    <>
      {activeThreadId && waitingRequests > 0 && <NeedsYouPill count={waitingRequests} open={paneShowsRequests(pane)} onOpen={() => panes().showTab(activeThreadId, 'needs')} />}
      {skipButton}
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
        aria-pressed={pane.open || topicOpen}
        aria-controls={pane.open ? 'hq-pane-panel' : undefined}
        disabled={!activeThreadId}
        onClick={() => (topicOpen ? topics.close() : activeThreadId && panes().toggle(activeThreadId))}
      >
        <PanelRight className="a-ic sm" aria-hidden="true" />
      </button>
    </>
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
      <div className="a-pane-head hq-chat-head">
        <ChatTitle title={title} />
        {modelName && (
          <Link to="/settings" className="hq-chat-model a-muted a-body-sm" title={t('settings_which_ai')}>
            {modelName}
          </Link>
        )}
        {activeThreadId && waitingRequests > 0 && <NeedsYouPill count={waitingRequests} open={paneShowsRequests(pane)} onOpen={() => panes().showTab(activeThreadId, 'needs')} />}
        {skipButton}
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
          aria-pressed={pane.open || topicOpen}
          aria-controls={pane.open ? 'hq-pane-panel' : undefined}
          disabled={!activeThreadId}
          onClick={() => (topicOpen ? topics.close() : activeThreadId && panes().toggle(activeThreadId))}
        >
          <PanelRight className="a-ic sm" aria-hidden="true" />
        </button>
      </div>
      <WalkAwayStrip walk={walk} />
      {skipOpen && <SkipPermissionsSheet skip={skip} onClose={() => setSkipOpen(false)} />}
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
          onClear={clearAway}
          onFoldsUndone={() => {
            foldsUndone()
            void topics.refresh()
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
        onScrub={scrubMessage}
        onPick={(text) => draft.setText(text)}
        onStop={handleStop}
        onSendNow={handleSendNow}
        onOpenUsed={setUsedFor}
        onOpenMade={openMade}
        onReply={(m) => {
          setReplyTo(m)
          focusInput()
        }}
        onStar={starMessage}
        onQuickReply={pickQuickReply}
        workInfo={(id) => sessionWorkInfo(watched.sessions, id)}
        topics={topics.list}
        openFailed={loading.failed}
        onRetryOpen={loading.retry}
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
        otherwise={slotFold ?? slotOffer ?? slotBrief}
        reviewedThrough={reviewedThrough || undefined}
        streaming={!!liveTurn}
        onRefreshThread={activeThreadId ? async () => {
          await loadMessages(activeThreadId)
          if (topics.on) await topics.refresh()
        } : undefined}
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

      {guard.drop && <EditImpactNote drop={guard.drop} onCancel={guard.cancel} />}
      {editing && (
        <div className="a-stale">
          <PencilLine className="a-ic sm" aria-hidden="true" />
          <span>
            {t('chat_editing')}. {t('chat_editing_line')}
          </span>
          <button
            type="button"
            className="a-btn quiet compact"
            onClick={stopEditing}
          >
            <X className="a-ic sm" aria-hidden="true" />
            {t('chat_stop_editing')}
          </button>
        </div>
      )}

      {topics.fold.active && (
        <FoldBar picking={topics.fold} messages={topics.list ? lookupMessages(topics.list.feed.items, topics.list.tail) : messages} onDone={() => void topics.refresh()} />
      )}
      {!topics.fold.active && (
        <ChatComposer
          ref={inputRef}
          value={input}
          onChange={draft.setText}
          onSend={(content) => void handleSend(content)}
          onStop={handleStop}
          onEditLast={editLast}
          onCancelEdit={editing ? stopEditing : undefined}
          running={!!liveTurn}
          busy={busy}
          onBusy={setBusyChoice}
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
      )}
    </div>
  )

  // A topic opened from a card, a chip or a search hit takes the side pane; closing it gives the pane back.
  const topicPage = topics.opened ? (
    <TopicPane
      key={topics.opened.topic.id}
      opened={topics.opened}
      sessions={watched.sessions}
      connected={connected}
      connState={connState}
      send={send}
      outbox={outboxChat}
      latestSaved={newestSaved(messages)}
      onClose={topics.close}
      onOpen={topics.open}
    />
  ) : undefined
  // A job's card opens its own chat in the same place.
  const streamPage = streamMark ? (
    <StreamPane key={streamMark.threadId} stream={streamMark} connected={connected} connState={connState} send={send} outbox={outboxChat} onClose={closeStream} />
  ) : undefined
  const side = activeThreadId ? (
    <WorkPane
      pane={pane}
      onTab={(tab) => panes().showTab(activeThreadId, tab)}
      onClose={() => panes().close(activeThreadId)}
      chatHelpers={chatHelpers}
      helpers={
        <SessionsPanel
          sessions={watched.sessions}
          desks={runningDesks}
          busy={watched.busy}
          onUnwatch={(id) => void watched.unwatch(id)}
          threadId={activeThreadId}
        />
      }
    />
  ) : undefined

  return (
    <TopicsUiContext.Provider value={topics.ui}>
      {active && topBarSlot && createPortal(narrowHeaderActions, topBarSlot)}
      <Panes
        detail={detail}
        detailLabel={title}
        side={streamPage ?? topicPage ?? (pane.open ? side : undefined)}
        sideLabel={t('chat_pane_toggle')}
        showDetail
        sideOpen={pane.open || !!topicPage || !!streamPage}
        className="hq-chat-panes"
        resizeKey="chat"
      />
      {findOpen && <ChatFind onClose={() => setFindOpen(false)} onOpenChat={openThread} />}
      {shelfOpen && <ShelfSheet initialTab="saved" onClose={() => setShelfOpen(false)} onOpenChat={(id) => { setShelfOpen(false); openThread(id) }} />}
      {usedFor && <WhatHqUsed steps={usedFor.toolSteps ?? []} credits={usedFor.stepCredits} onClose={() => setUsedFor(null)} />}
    </TopicsUiContext.Provider>
  )
}
