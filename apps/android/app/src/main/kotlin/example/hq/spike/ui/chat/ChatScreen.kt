package example.hq.spike.ui.chat

import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.shell.AttentionOrInline
import example.hq.spike.ui.shell.SnackbarRow
import example.hq.spike.ui.shell.rememberAttentionKey
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.tween
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshotFlow
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.res.stringResource
import kotlinx.coroutines.launch
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.ChipState
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.LocalGoTo
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Motion
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

/** Set while a running job opened from Work is on screen: its steps are shown in place of the reply being written. */
val LocalJobNow = compositionLocalOf<(@Composable () -> Unit)?> { null }

/** The Chat v2 board of the design: chat name row, the conversation or the empty start, and the composer. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ChatScreen(
    state: ChatUiState, actions: ChatActions, status: example.hq.spike.data.Connection = example.hq.spike.data.Connection.Connected, onStartHq: () -> Unit = {}, onAiKeys: () -> Unit = {},
    onSignIn: () -> Unit = {},
    /** What this chat waits on the owner for, drawn between the conversation and the composer. */
    needs: @Composable () -> Unit = {},
    /** True when [needs] draws an approval card; it then takes the slot, and an offer waits. */
    hasNeeds: Boolean = false,
    /** The composer's mic: dictates into the message box from the cursor (the selection's start and end), or opens the page that sets the speech model up. */
    onVoice: (Int, Int) -> Unit = { _, _ -> },
    /** Calls POST /api/chat/threads/{id}/reviewed from the latest tainted reply. */
    onMarkReviewed: (suspend (String, String) -> Unit)? = null,
    onRefreshThread: () -> Unit = {},
) {
    val problemBar = ProblemBar.forState(status)
    // With the keyboard up the conversation has little room on a small phone: what HQ merely mentions waits, only an approval or an offer to answer stays.
    val typing = WindowInsets.isImeVisible
    val clock = rememberNowClock(state.nowShowAt)
    val now = if (typing) emptyList() else NowSuggestions.forState(state, hasNeeds, problemBar != null, clock)
    // A reply that asks a question with buttons is the one thing to answer: no offer, ask or pill is drawn beside it.
    val asking = QuickReplies.asking(state.messages)
    val hasBrief = !typing && Briefs.shows(state, hasNeeds, problemBar != null)
    val slot = ChatSlot.pick(hasNeeds, state.offered?.offer, state.offerResult, state.localOffer, now.isNotEmpty(), asking, hasBrief)
    LaunchedEffect(hasNeeds) { actions.onAsksOwner(hasNeeds) }
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            if (problemBar == null) example.hq.spike.ui.connection.ChatBanner(status, onStartHq, onAiKeys)
            // Until HQ has sent the chat again, what is shown is this phone's copy, and says from when.
            state.savedAtMs?.let { SavedCopyLine(it) }
            // One long chat: no chat name row and no switcher. The bar shows only while an earlier chat is open, from a search result or a link.
            val job = state.job
            if (job != null) {
                BackHandler(enabled = state.pressed == null && state.used == null && !state.addOpen && state.picker == null && state.page == null && state.note == null && !state.sessions.open && state.export == null, onBack = actions.onBackToMain)
                StreamBar(job, actions.onBackToMain)
            } else if (state.earlier) EarlierBar(actions.onBackToMain, Modifier.fillMaxWidth())
            // A topic's own chat is on the Topics screen: its bar names it and leads back to the list.
            val topicChat = state.topics.chat
            if (topicChat != null && state.topics.page == null) {
                BackHandler(enabled = state.pressed == null && state.used == null && !state.addOpen && state.picker == null && state.page == null && state.note == null && !state.sessions.open && state.export == null, onBack = actions.onBackToMain)
                TopicChatBar(topicChat, onBack = actions.onBackToMain) { actions.onOpenTopic(topicChat, null) }
            }
            // One circle per helper that runs now; nothing is drawn while none does.
            HelperStoryRow(state.sessions, actions.onOpenSessions, onOpenTeam = actions.onOpenTeam)
            Box(Modifier.weight(1f).fillMaxWidth()) {
                val topicPage = state.topics.page
                // An open topic is a page over the chat. The chat stays composed under it (so Back lands on the same place) and is hidden from a screen reader.
                Box(if (topicPage != null) Modifier.fillMaxSize().clearAndSetSemantics {} else Modifier.fillMaxSize()) {
                    if (state.messages.isEmpty() && state.topics.items.isEmpty() && state.live == null && !TopicThread.shows(state.topics.chatPast)) if (topicChat != null) EmptyTopicChat(state.topics.chatDetail, rememberBlockActions(state, actions), actions.onSay) { at -> actions.onOpenTopic(topicChat, at) } else EmptyChat(Suggestions.visible(state.suggestions, state.pillsCleared), actions.onDraft, state.pillChoices, actions.onFewer, actions.onNever) else key(state.threadId) { Conversation(state, actions, onMarkReviewed, onRefreshThread) }
                }
                if (topicPage != null) TopicPageView(state, topicPage, actions, rememberBlockActions(state, actions))
            }
            val pick = state.topics.pick
            val drop = state.topics.drop
            if (drop != null) {
                EditDropBar(drop, actions.topicEdits)
            } else if (pick != null) {
                // Picking messages: the bar takes the place of the box until the owner folds, moves or cancels.
                if (pick.mode == PickMode.Fold) FoldBar(pick, actions.topicEdits) else MoveBar(pick, actions.topicEdits)
            } else {
                SlotOverBox(
                    key = slot,
                    slot = {
                        when (slot) {
                            SlotItem.Approval -> needs()
                            SlotItem.Offer -> OfferSlot(state, actions)
                            SlotItem.LocalOffer -> state.localOffer?.let { LocalOfferSlot(it) { accepted -> actions.onLocalOfferAnswer(it.kind, accepted) } }
                            SlotItem.Brief -> BriefSlot(state, actions.brief)
                            SlotItem.Now -> NowSlot(now, actions.onNowPick, actions.onNowAnswer)
                            SlotItem.None -> {}
                        }
                        // HQ's offer to fold the last stretch into a topic: only while nothing else wants the slot, and not beside a question.
                        if (slot == SlotItem.None && !asking && !typing) TopicsSuggestion.offer(state)?.let { FoldSuggestionView(it, actions.topicEdits) }
                    },
                    box = {
                        problemBar?.let { ProblemBarView(it, onSignIn) }
                        Composer(state, actions, onVoice)
                    },
                )
            }
        }
    }
}

@Composable
private fun SavedCopyLine(savedAtMs: Long) {
    val words = example.hq.spike.ui.shell.rememberWords()
    Text(
        example.hq.spike.ui.connection.OfflineStrip.saved(words, savedAtMs), style = example.hq.spike.ui.theme.HqType.Caption,
        color = example.hq.spike.ui.theme.Mts.InkMuted, modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
    )
}

/** Chip and tap behaviour for rich blocks, built from the chat state. */
@Composable
private fun rememberBlockActions(state: ChatUiState, actions: ChatActions): BlockActions {
    val go = LocalGoTo.current
    return remember(state.openingNote, state.missingNotes, state.topics.on, state.topics.hasChats, state.topics.chats, actions) {
        BlockActions(
            onOpenNote = actions.onOpenNote, onOpenChart = actions.onOpenChart, onOpenTable = actions.onOpenTable,
            onOpenTasks = { go(Place.Tasks) }, onCopied = { actions.onNotice("Copied") }, onOpenFile = actions.onOpenFile, onExportFile = actions.onExportFile,
            onOpenId = { id -> actions.onNotice(id) }, onOpenLink = actions.onOpenLink,
            onOpenTopic = if (state.topics.on) ({ ref, focus -> actions.onOpenTopic(ref, null); if (focus) actions.onFocusComposer() }) else null,
            onTopicChat = if (state.topics.hasChats) ({ ref -> actions.onTopicChat(ref); go(Place.Topics) }) else null,
            topicNow = { id -> TopicNow.of(state.topics.chats.firstOrNull { it.id == id }) },
            chipState = { path ->
                when {
                    path in state.missingNotes -> ChipState.Missing
                    path == state.openingNote -> ChipState.Opening
                    else -> ChipState.Ready
                }
            },
        )
    }
}

/**
 * What sits over the whole shell, bars included: pages, the note sheet and the line at the bottom. [underPicture] is any
 * other full page of the shell: it covers the chat's sheets, and a picture opened from it must still cover it.
 */
@Composable
fun ChatOverlays(state: ChatUiState, actions: ChatActions, onOpenHelper: (String) -> Unit = {}, underPicture: @Composable () -> Unit = {}, onOpenInNotes: (String) -> Unit = {}) {
    val go = LocalGoTo.current
    val blocks = rememberBlockActions(state, actions)
    val pickers = rememberSystemPickers(actions.onFiles, actions.onNotice)
    // The Plus menu and the message menu are sheets that rise from the bottom: with the keyboard up they would be squeezed into what it leaves.
    val keyboard = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
    val focusManager = androidx.compose.ui.platform.LocalFocusManager.current
    val menuUp = state.addOpen || state.pressed != null
    LaunchedEffect(menuUp) { if (menuUp) { focusManager.clearFocus(); keyboard?.hide() } }
    Box(Modifier.fillMaxSize()) {
        when (val page = state.page) {
            is Page.SelectText -> SelectTextPage(page.text, actions.onClosePage, blocks.takeIf { page.formatted })
            is Page.Chart -> ChartPage(page.spec, actions.onClosePage)
            is Page.Table -> TablePage(page, actions.onClosePage, blocks.onOpenNote) { actions.onNotice("Copied the table") }
            // Drawn further down, over the note sheet it may have been opened from.
            is Page.Picture, null -> {}
        }
        state.note?.let { sheet ->
            NoteSheetView(
                sheet, blocks, actions.onCloseNote, onOpenInNotes = { actions.onCloseNote(); go(Place.Notes); onOpenInNotes(sheet.path) },
                onAsk = { actions.onAskAboutNote(sheet.path) }, onMenu = { actions.onNoteMenu(true) },
            )
        }
        if (state.noteMenu) state.note?.let { sheet ->
            NoteMenuSheet(sheet, NoteMenuActions(
                onClose = { actions.onNoteMenu(false) }, onTogglePin = actions.onTogglePin, onAsk = { actions.onAskAboutNote(sheet.path) },
                onExport = actions.onExport, onNotice = actions.onNotice,
            ))
        }
        state.export?.let { ExportOverlay(it, ExportActions(actions.onExportFormat, actions.onExportClose, actions.onExportAgain, actions.onNotice)) }
        if (state.sessions.open) HelperDetailSheet(state.sessions, actions, onOpenHelper)
        if (state.sessions.openedTeam != null) TeamSheet(state.sessions, actions)
        if (state.addOpen) AddSheet(actions, pickers)
        state.picker?.let { PickerSheet(it, actions) }
        state.pressed?.let { id -> state.findMessage(id)?.let { MessageActionsSheet(state, it, blocks, actions) } }
        state.topics.fix?.let { TopicFixSheet(it, actions.topicEdits) }
        state.topics.choice?.let { c ->
            val title = if (c.purpose == ChoosePurpose.MergeInto) stringResource(R.string.topic_fix_merge_title, state.topics.fix?.ref?.name.orEmpty()) else stringResource(R.string.topic_pick_title)
            TopicChooserSheet(c, title, actions.topicEdits)
        }
        state.topics.groupOpen?.let { id ->
            (state.topics.items.firstOrNull { it.itemId == id } as? example.hq.spike.data.TopicItem.Group)?.let { TopicGroupSheet(it, actions.onOpenTopic, actions.onCloseGroup) }
        }
        state.used?.let { id ->
            state.findMessage(id)?.let { m ->
                UsedSheet(ReplyUsages.of(m.tools), onOpenNote = { path -> actions.onCloseUsed(); actions.onOpenNote(path) }, onOpenPage = actions.onOpenLink, onClose = actions.onCloseUsed)
            }
        }
        underPicture()
        (state.page as? Page.Picture)?.let { PicturePage(it.source, actions.onClosePage, actions.onOpenFileOutside) }
        // A page, a sheet or the picker hides the bar, so a notice from here sits at the screen edge, not over the bar.
        val coversBar = state.page != null || state.note != null || state.export != null || state.sessions.open || state.addOpen || state.picker != null || state.pressed != null || state.used != null || state.topics.groupOpen != null || state.topics.fix != null || state.topics.choice != null
        androidx.compose.runtime.CompositionLocalProvider(example.hq.spike.ui.shell.LocalCoversBar provides coversBar) {
            state.notice?.let { Snack(it, actions, Modifier.align(Alignment.BottomCenter)) }
        }
    }
}

/** The way back to the main chat, shown only while an earlier chat is open (from a search result or a link). */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun EarlierBar(onBack: () -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(24.dp)
    // Two lines when large text leaves no room beside each other, so neither half is cut.
    FlowRow(
        modifier.padding(start = 16.dp, end = 16.dp).fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
            .clickable(role = Role.Button, onClickLabel = stringResource(R.string.chat_back_to_main), onClick = onBack).padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Text(stringResource(R.string.chat_earlier_bar), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(end = 12.dp))
        Text(stringResource(R.string.chat_back_to_main), style = HqType.BodyBold, color = Mts.Ink)
    }
}

@Composable
private fun Conversation(state: ChatUiState, actions: ChatActions, onMarkReviewed: (suspend (String, String) -> Unit)? = null, onRefreshThread: () -> Unit = {}) {
    // The list runs from the bottom, so the newest item is first and the failed card sits under a half-written reply.
    // A message waiting for a topic is drawn on that topic's page, not here.
    val waitingFirst = remember(state.messages) { state.messages.filter { it.queued && it.topic == null }.asReversed() }
    // Helper lines of one piece of work fold into one row; everything else is a bubble. With topics on, the server's cards and markers stand in the list too.
    val folds = remember(state.topics.items, state.topics.away) { state.topics.away?.let { TopicAway.folds(state.topics.items, it.leftAt, it.now) } }
    // In a topic's chat, what was said about the topic elsewhere stands among its own messages.
    val past = state.topics.chatPast?.takeIf { it.topicId == state.topics.chat?.id }
    val shown = remember(state.messages, past, state.hasOlder, state.hasNewer) { TopicThread.merge(state.messages, past, state.hasOlder, state.hasNewer) }
    val newestFirst = remember(shown, state.topics.items, folds) { ChatDays.mark(TopicItems.build(shown.filterNot { it.queued }, state.topics.items, folds = folds)).asReversed() }
    val opened = remember { mutableStateMapOf<String, Boolean>() }
    val blocks = rememberBlockActions(state, actions)
    // What a row reads of the chat besides its message: the same object while the draft or the streamed words change, so a row is not drawn again for them.
    val ctx = remember(shown, state.editing, state.offline, state.running, state.threadId, onMarkReviewed, onRefreshThread) {
        MessageContext(shown, state.editing, state.offline, state.running, state.threadId, onMarkReviewed, onRefreshThread)
    }
    // The rows below the newest message: those waiting on the phone, and a reply that failed or is being written.
    // An idle topic chat ends with what the owner may want to say next, until something is said.
    val starters = remember(state.topics.chatDetail, past, state.messages, state.running, state.live != null, state.failed, waitingFirst) { TopicStart.under(state) }
    // With the conversation on screen the top of it is out of view, so what is still open is said again beside the box.
    val stillOpen = TopicStart.open(state)
    val below = waitingFirst.size + (if (state.failed || state.live != null) 1 else 0) + (if (starters.isNotEmpty()) 1 else 0) + (if (stillOpen.isNotEmpty()) 1 else 0)
    val chat = state.threadId.orEmpty()
    val back = remember { ReadingPlace.of(chat, newestFirst) }
    val list = rememberLazyListState(back?.let { it.first + below } ?: 0, back?.second ?: 0)
    example.hq.spike.ui.shell.ReselectEffect(Place.Chat, list, readsAgain = false)
    val away by remember { derivedStateOf { list.firstVisibleItemIndex > LATEST_AFTER } }
    // A reply that lands while the reader is further back is said on the button that leads down to it.
    val newestReply = remember(state.messages) { state.messages.lastOrNull { it.speaker == Speaker.Reply }?.id }
    var seenReply by remember { mutableStateOf(newestReply) }
    LaunchedEffect(away, newestReply) { if (!away) seenReply = newestReply }
    // Where the reader is, kept for the resume point: the message at the top edge once they have read back, nothing at the latest.
    val itemsNow by androidx.compose.runtime.rememberUpdatedState(newestFirst)
    val belowNow by androidx.compose.runtime.rememberUpdatedState(below)
    LaunchedEffect(list) {
        snapshotFlow { list.firstVisibleItemIndex to list.isScrollInProgress }.collect { (at, moving) ->
            if (!moving) example.hq.spike.ui.shell.ResumePoint.chatAnchor = if (at > LATEST_AFTER) anchorOf(itemsNow.getOrNull(at - belowNow)) else null
        }
    }
    DisposableEffect(list) {
        onDispose {
            val at = list.firstVisibleItemIndex
            val row = itemsNow.getOrNull(at - belowNow)
            ReadingPlace.leave(chat, row?.let { ReadingPlace.At(it.key, list.firstVisibleItemScrollOffset, near = at <= LATEST_AFTER, newest = itemsNow.firstOrNull()?.key) })
        }
    }
    val foldPick = state.topics.pick?.takeIf { it.mode == PickMode.Fold }
    val scope = rememberCoroutineScope()
    // A search result opened here: scroll to the message and mark it for a moment.
    var lit by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(state.focus) {
        val id = state.focus?.id ?: return@LaunchedEffect
        // A message a card or marker hides is found by the item that stands for it.
        val byItem = state.focus.itemId?.let { TopicItems.indexOfItem(newestFirst, it) } ?: -1
        val at = if (byItem >= 0) byItem else WorkRows.indexOfMessage(newestFirst, id)
        if (at < 0 || !ReadingPlace.takeFocus(state.focus)) return@LaunchedEffect
        // A result inside a folded row opens the row, so the message it found is the one on screen.
        (newestFirst[at] as? ChatItem.Work)?.let { opened[it.key] = true }
        // The list runs from the bottom: a negative offset lifts the message off the bottom edge so what came after it shows too.
        list.scrollToItem(below + at, -list.layoutInfo.viewportSize.height / 3)
        lit = (newestFirst[at] as? ChatItem.Topic)?.item?.itemId ?: id
        delay(LIT_MS)
        lit = null
    }
    // In an old place the bottom of the list is not the latest: reaching it brings in the next stretch.
    LaunchedEffect(list, state.hasNewer, state.threadId) {
        if (!state.hasNewer) return@LaunchedEffect
        snapshotFlow { list.firstVisibleItemIndex }.collect { if (it <= LATEST_AFTER) actions.onLoadNewer() }
    }
    OnBump(state.scrollToBottom) { list.animateScrollToItem(0) }
    // Only when a reply starts: while it grows, the list holds the bottom edge by itself, and a reader who has scrolled up inside a long reply is left where they are.
    LaunchedEffect(state.live != null) { if (state.live != null && list.firstVisibleItemIndex <= LATEST_AFTER) list.scrollToItem(0) }
    LaunchedEffect(list, state.hasOlder, state.threadId) {
        snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }
            .collect { (last, total) -> if (last != null && last >= total - OLDER_AHEAD) actions.onLoadOlder() }
    }
    // What the list's rows read, taken out of [state] here. The list builds its rows again whenever the block below captures something
    // new, and [state] is new for every key typed: capturing it rebuilt every row on screen per letter.
    val failed = state.failed
    val live = state.live
    val jobNow = LocalJobNow.current
    val helpers = state.sessions.sessions
    val foldingBusy = state.topics.away?.busy == true
    val topicIntro = state.topics.chat?.takeIf { !state.hasOlder }
    val topicDetail = state.topics.chatDetail
    val topicShown = TopicThread.shows(past)
    val moreBefore = past?.older == true
    // What was said elsewhere arrives after the chat's own messages: a reader at the bottom stays at the bottom.
    LaunchedEffect(topicShown) { if (topicShown && list.firstVisibleItemIndex <= LATEST_AFTER + below) list.scrollToItem(0) }
    // The way back to the latest sits in its own row under the list, so it never lies over a message.
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
        LazyColumn(
            Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom),
        ) {
            // Messages waiting on the phone sit below a reply that is still being written: they go after it.
            items(waitingFirst, key = { it.id }, contentType = { Speaker.User }) { m -> PickableMessage(m.id, TopicPicks.pickable(m), foldPick, actions.topicEdits.onToggle) { MessageItem(m, ctx, actions, blocks) } }
            if (failed && live == null) item(key = "failed", contentType = "failed") { FailedCard(actions.onRetry) }
            if (jobNow != null) item(key = "job-now", contentType = "job-now") { jobNow() }
            else live?.let { item(key = "live", contentType = "live") { LiveReplyBubble(it, blocks) } }
            if (starters.isNotEmpty()) item(key = "topic-starters", contentType = "topic-starters") { TopicStarterRow(starters, actions.onSay) }
            if (stillOpen.isNotEmpty()) item(key = "topic-open", contentType = "topic-open") { OpenWorkBeside(stillOpen, actions.onSay) }
            // A row is reused for a row of its own kind, so scrolling back through a long chat does not rebuild a reply as a day label.
            items(newestFirst, key = { it.key }, contentType = { ChatItems.contentType(it) }) { entry ->
                when (entry) {
                    is ChatItem.Bubble -> PickableMessage(entry.message.id, TopicPicks.pickable(entry.message), foldPick, actions.topicEdits.onToggle) {
                        MessageItem(entry.message, ctx, actions, blocks, lit = entry.message.id == lit)
                    }
                    is ChatItem.Work -> WorkRowView(
                        entry, WorkRows.info(helpers, entry.sessionId), opened[entry.key] == true,
                        { opened[entry.key] = opened[entry.key] != true }, blocks,
                    )
                    is ChatItem.Topic -> TopicRowView(entry.item, entry.item.itemId == lit, actions.onOpenTopic, actions.onOpenGroup, actions.topicEdits.onOpenFix)
                    is ChatItem.Day -> DayLabelView(entry.at)
                    is ChatItem.Fold -> FoldLineView(entry.folds, foldingBusy, actions.onUndoFolds)
                }
            }
            // The first thing in a topic's chat is where the topic stands: what came before this chat is one tap away.
            topicIntro?.let { ref -> item(key = "topic-intro", contentType = "topic-intro") { TopicChatIntro(topicDetail, blocks, actions.onSay, topicShown, moreBefore) { at -> actions.onOpenTopic(ref, at) } } }
        }
        // Reading old history: the day the top of the screen is on, so a long scroll back keeps its bearings.
        if (state.topics.on) {
            val backDay by remember(newestFirst) { derivedStateOf {
                val key = list.layoutInfo.visibleItemsInfo.lastOrNull()?.key
                newestFirst.firstOrNull { it.key == key }?.let { TopicWords.timeOf(it) }
            } }
            val shown = backDay?.takeIf { away && TopicWords.isEarlierDay(it, java.time.Instant.now(), java.time.ZoneId.systemDefault()) }
            if (shown != null) ScrolledBackLabel(remember(shown) { TopicWords.longDate(shown) }, Modifier.align(Alignment.TopCenter).padding(top = 6.dp))
        }
        }
        // The row opens and closes over a moment: it takes room from the list, and a snap of its whole height in the middle of a scroll reads as a hitch.
        Box(Modifier.fillMaxWidth().animateContentSize(tween(Motion.FAST_MS, easing = Motion.Enter)), contentAlignment = Alignment.Center) {
            if (state.hasNewer || away) {
                Box(Modifier.padding(vertical = 4.dp)) {
                    if (state.hasNewer) LatestPill(Modifier, R.string.chat_back_to_latest, actions.onToLatest)
                    else LatestPill(Modifier, LatestLabel.of(seenReply, newestReply, writing = live != null)) { scope.launch { list.animateScrollToItem(0) } }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun MessageItem(m: UiMessage, ctx: MessageContext, actions: ChatActions, blocks: BlockActions, lit: Boolean = false) {
    // Reply and star need the server's id, which a message still on its way does not have yet.
    val saved = !m.id.startsWith("local-") && !m.sending && !m.queued
    Column(
        Modifier.then(if (lit) Modifier.clip(RoundedCornerShape(12.dp)).background(Mts.Surface200) else Modifier).swipeToReply(saved && !m.elsewhere && ctx.editing == null) { actions.onReply(m.id) }.combinedClickable(
            interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = null,
            onLongClickLabel = "Message actions", onClick = {}, onLongClick = { if (!m.sending && !m.queued) actions.onLongPress(m.id) },
        ),
    ) {
        MarkLine(m, m.replyTo?.let { id -> ctx.messages.firstOrNull { it.id == id } })
        if (m.speaker == Speaker.User) {
            UserBubble(
                m.text, m.sending || m.queued, m.files, actions.onOpenFile,
                spoken = m.spoken,
                sendStatus = MessageSendState.statusFor(ctx.messages, m.id, offline = ctx.offline, running = ctx.running),
                onRetrySend = { actions.onRetrySend(m.id) },
                onRemove = { actions.onRemoveQueued(m.id) },
                onSendNow = actions.onSendNow,
                refused = m.refused,
                onHold = if (m.sending || m.queued) null else ({ actions.onLongPress(m.id) }),
            )
            m.stream?.let { StreamCard(it, actions.onOpenJob, actions.onStopJob, Modifier.align(Alignment.End)) }
        } else {
            m.stream?.let { StreamFrom(it, actions.onOpenJob) }
            val quick = remember(ctx.messages, m) { if (saved) QuickReplies.stateOf(ctx.messages, m) else null }
            val lastReplyId = remember(ctx.messages) { ctx.messages.lastOrNull { it.speaker == Speaker.Reply }?.id }
            val newestRenderedId = remember(ctx.messages) { ctx.messages.lastOrNull { !it.id.startsWith("local-") && !it.sending && !it.queued }?.id }
            ReplyBubble(
                m, blocks, onUsed = if (saved) actions.onUsed else null, quick = quick, onQuickReply = actions.onQuickReply, onQuickOther = actions.onQuickOther,
                showReviewedButton = saved && !ctx.running && m.id == lastReplyId && !m.taint.isNullOrBlank() && newestRenderedId != null,
                threadId = ctx.threadId,
                through = newestRenderedId,
                onMarkReviewed = ctx.onMarkReviewed,
                onRefreshThread = ctx.onRefreshThread,
            )
        }
        MessageTime(m)
    }
}

/** Shown when the list is scrolled up: one tap returns to the newest message. */
@Composable
private fun LatestPill(modifier: Modifier, label: Int, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CircleShape).clickable(role = Role.Button, onClick = onClick).padding(start = 14.dp, end = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(stringResource(label), style = HqType.ToolLine, color = Mts.Ink)
        Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp), tint = Mts.Ink)
    }
}

private const val LATEST_AFTER = 2

/** What the button back to the latest says: that there is something the reader has not seen, when there is. */
internal object LatestLabel {
    fun of(seen: String?, newest: String?, writing: Boolean): Int = if (writing || seen != newest) R.string.chat_new_reply else R.string.chat_latest
}

/** The message a row stands for when the reader's place is kept; a card or marker has none. */
private fun anchorOf(item: ChatItem?): String? = when (item) {
    is ChatItem.Bubble -> item.message.id.takeUnless { item.message.queued || item.message.elsewhere }
    is ChatItem.Work -> item.messages.firstOrNull { !it.elsewhere }?.id
    else -> null
}
private const val OLDER_AHEAD = 3
private const val LIT_MS = 2_000L

private fun iconFor(group: String): ImageVector = when (group) {
    "tasks" -> HqIcons.Tasks
    "notes" -> HqIcons.Notes
    else -> HqIcons.Spark
}

@Composable
private fun EmptyChat(suggestions: List<Suggestion>, onPick: (String) -> Unit, choices: Boolean, onFewer: (String) -> Unit, onNever: (String) -> Unit) {
    // Sits on the composer. With the keyboard up or large text it no longer fits, so it scrolls, starting at the chips.
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Bottom) {
    Column(Modifier.verticalScroll(rememberScrollState(), reverseScrolling = true).padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Image(painterResource(R.drawable.hq_mark), null, Modifier.size(56.dp).alpha(0.8f), contentScale = ContentScale.Fit)
        Column {
            Text(stringResource(R.string.chat_what_would_you_like), style = HqType.H2, color = Mts.Ink)
            Text(stringResource(R.string.chat_hq_can_read_your), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(top = 4.dp))
        }
        suggestions.take(Suggestions.MAX).forEach { s -> SuggestionChip(iconFor(s.group), Suggestions.cap(s.label), s.id.takeIf { choices && it.isNotEmpty() }, onFewer, onNever) { onPick(s.text) } }
    }
    }
}

/** A pill fills the box when tapped. Press and hold (or TalkBack's actions) offers Fewer like this and Never show this. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SuggestionChip(icon: ImageVector, label: String, capability: String?, onFewer: (String) -> Unit, onNever: (String) -> Unit, onClick: () -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    var menu by remember { androidx.compose.runtime.mutableStateOf(false) }
    val fewer = stringResource(R.string.chat_pill_fewer)
    val never = stringResource(R.string.chat_pill_never)
    Box {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
                .combinedClickable(
                    role = Role.Button, onClick = onClick, onLongClickLabel = if (capability != null) stringResource(R.string.chat_pill_hold_hint) else null,
                    onLongClick = if (capability != null) { { menu = true } } else null,
                )
                .then(
                    if (capability == null) Modifier else Modifier.semantics {
                        customActions = listOf(
                            CustomAccessibilityAction(fewer) { onFewer(capability); true },
                            CustomAccessibilityAction(never) { onNever(capability); true },
                        )
                    },
                )
                .padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(icon, null, Modifier.size(22.dp), tint = Mts.BrandBlue)
            Text(label, style = HqType.ChipTitle, color = Mts.Ink)
        }
        if (capability != null) {
            DropdownMenu(menu, { menu = false }) {
                DropdownMenuItem({ Text(fewer, style = HqType.Body, color = Mts.Ink) }, { menu = false; onFewer(capability) })
                DropdownMenuItem({ Text(never, style = HqType.Body, color = Mts.Ink) }, { menu = false; onNever(capability) })
            }
        }
    }
}

/** One line at the bottom: what just happened, and sometimes a word to undo it. The shell closes it. */
@Composable
private fun Snack(notice: Notice, actions: ChatActions, modifier: Modifier) {
    AttentionOrInline(if (notice.action != null) AttentionKind.UndoSnackbar else AttentionKind.Snackbar, rememberAttentionKey(), modifier.navigationBarsPadding(), actions.onDismissNotice, restartOn = notice, timeoutMs = notice.timeoutMs) { m ->
        if (notice.shelf != null && notice.action != null) StarSnackRow(notice.text, notice.shelf, notice.action, actions.onOpenShelf, actions.onUndo, m)
        else SnackbarRow(notice.text, notice.action, actions.onUndo, m)
    }
}

