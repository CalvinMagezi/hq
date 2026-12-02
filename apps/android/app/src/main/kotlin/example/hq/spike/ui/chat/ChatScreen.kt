package example.hq.spike.ui.chat

import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.shell.AttentionOrInline
import example.hq.spike.ui.shell.SnackbarRow
import example.hq.spike.ui.shell.rememberAttentionKey
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.runtime.LaunchedEffect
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
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

/** The Chat v2 board of the design: chat name row, the conversation or the empty start, and the composer. */
@Composable
fun ChatScreen(
    state: ChatUiState, actions: ChatActions, status: example.hq.spike.data.Connection = example.hq.spike.data.Connection.Connected, onStartHq: () -> Unit = {}, onAiKeys: () -> Unit = {},
    onSignIn: () -> Unit = {},
    /** What this chat waits on the owner for, drawn between the conversation and the composer. */
    needs: @Composable () -> Unit = {},
    /** True when [needs] draws an approval card; it then takes the slot, and an offer waits. */
    hasNeeds: Boolean = false,
    /** The composer's mic: opens the voice sheet, or the page that sets it up. */
    onVoice: () -> Unit = {},
) {
    val problemBar = ProblemBar.forState(status)
    val chips = FollowUpChips.forState(state, hasNeeds, problemBar != null)
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            if (problemBar == null) example.hq.spike.ui.connection.ChatBanner(status, onStartHq, onAiKeys)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                NameRow(state, actions, Modifier.weight(1f))
                if (state.sessions.count > 0) SessionsButton(state.sessions, actions.onOpenSessions)
            }
            DrivingStrip(state.sessions, actions.onOpenSessions)
            Box(Modifier.weight(1f).fillMaxWidth()) {
                if (state.messages.isEmpty() && state.live == null) EmptyChat(Suggestions.visible(state.suggestions, state.pillsCleared), actions.onDraft, state.pillChoices, actions.onFewer, actions.onNever) else Conversation(state, actions)
                SlashPalette(state.draft, actions.onSlash, Modifier.align(Alignment.BottomCenter))
            }
            when (ChatSlot.pick(hasNeeds, state.offered?.offer, state.offerResult, chips.isNotEmpty(), state.localOffer)) {
                SlotItem.Approval -> needs()
                SlotItem.Offer -> OfferSlot(state, actions)
                SlotItem.LocalOffer -> state.localOffer?.let { LocalOfferSlot(it) { accepted -> actions.onLocalOfferAnswer(it.kind, accepted) } }
                SlotItem.Chips -> FollowUpChipsSlot(chips, state.messages.lastOrNull()?.id.orEmpty(), actions.onFollowUp)
                SlotItem.None -> {}
            }
            problemBar?.let { ProblemBarView(it, onSignIn) }
            Composer(state, actions, onVoice)
        }
    }
}

/** Chip and tap behaviour for rich blocks, built from the chat state. */
@Composable
private fun rememberBlockActions(state: ChatUiState, actions: ChatActions): BlockActions {
    val go = LocalGoTo.current
    return remember(state.openingNote, state.missingNotes, actions) {
        BlockActions(
            onOpenNote = actions.onOpenNote, onOpenChart = actions.onOpenChart, onOpenTable = actions.onOpenTable,
            onOpenTasks = { go(Place.Tasks) }, onCopied = { actions.onNotice("Copied") }, onOpenFile = actions.onOpenFile, onExportFile = actions.onExportFile,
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

/** What sits over the whole shell, bars included: pages, the note sheet, the chats sheet and the line at the bottom. */
@Composable
fun ChatOverlays(state: ChatUiState, actions: ChatActions, onOpenInNotes: (String) -> Unit = {}) {
    val go = LocalGoTo.current
    val blocks = rememberBlockActions(state, actions)
    val pickers = rememberSystemPickers(actions.onFiles)
    Box(Modifier.fillMaxSize()) {
        when (val page = state.page) {
            is Page.SelectText -> SelectTextPage(page.text, actions.onClosePage)
            is Page.Chart -> ChartPage(page.spec, actions.onClosePage)
            is Page.Table -> TablePage(page, actions.onClosePage) { actions.onNotice("Copied the table") }
            null -> {}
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
        if (state.chatsOpen) ChatsSheet(state, actions)
        if (state.sessions.open) SessionsSheet(state.sessions, actions)
        if (state.addOpen) AddSheet(actions, pickers)
        state.picker?.let { PickerSheet(it, actions) }
        state.pressed?.let { id -> state.messages.firstOrNull { it.id == id }?.let { MessageActionsSheet(state, it, blocks, actions) } }
        // A page, a sheet or the picker hides the bar, so a notice from here sits at the screen edge, not over the bar.
        val coversBar = state.page != null || state.note != null || state.export != null || state.chatsOpen || state.sessions.open || state.addOpen || state.picker != null || state.pressed != null
        androidx.compose.runtime.CompositionLocalProvider(example.hq.spike.ui.shell.LocalCoversBar provides coversBar) {
            state.notice?.let { Snack(it, actions, Modifier.align(Alignment.BottomCenter)) }
        }
    }
}

@Composable
private fun NameRow(state: ChatUiState, actions: ChatActions, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(24.dp)
    var menuOpen by remember { androidx.compose.runtime.mutableStateOf(false) }
    val balance = example.hq.spike.ui.usage.LocalBalance.current
    val onBalance = example.hq.spike.ui.usage.LocalOnBalance.current
    val model = example.hq.spike.ui.usage.LocalModel.current
    val currentRow = state.threadId?.let { id -> state.chats.firstOrNull { it.id == id } }
    Box(modifier) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp).heightIn(min = 48.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
                .clickable(role = Role.Button, onClickLabel = stringResource(R.string.chat_title_menu_label)) { menuOpen = true }.padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (state.messages.any { it.spoken }) HqIcons.Mic else HqIcons.Chat, null, Modifier.size(20.dp), tint = Mts.InkMuted)
            Text(state.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp), tint = Mts.InkMuted)
        }
        DropdownMenu(menuOpen, { menuOpen = false }) {
            balance?.let { chip ->
                DropdownMenuItem(
                    text = { Text(chip.label, style = HqType.Body, color = Mts.Ink) },
                    onClick = { menuOpen = false; onBalance(chip.target) },
                )
            }
            val modelText = if (!model.isNullOrBlank()) stringResource(R.string.chat_title_model, model) else stringResource(R.string.chat_title_model_unset)
            DropdownMenuItem(
                text = { Text(modelText, style = HqType.BodySm, color = Mts.InkMuted) },
                onClick = { menuOpen = false },
            )
            currentRow?.let { row ->
                DropdownMenuItem(
                    text = { Text(stringResource(if (row.pinned) R.string.chat_unpin else R.string.chat_pin), style = HqType.Body, color = Mts.Ink) },
                    onClick = { menuOpen = false; actions.onPinChat(row.id) },
                )
            }
            DropdownMenuItem(
                text = { Text(stringResource(R.string.chat_title_all_chats), style = HqType.BodyBold, color = Mts.Ink) },
                onClick = { menuOpen = false; actions.onOpenChats() },
            )
        }
    }
}

@Composable
private fun Conversation(state: ChatUiState, actions: ChatActions) {
    // The list runs from the bottom, so the newest item is first and the failed card sits under a half-written reply.
    val (waiting, shown) = state.messages.partition { it.queued }
    val newestFirst = shown.asReversed()
    val waitingFirst = waiting.asReversed()
    val blocks = rememberBlockActions(state, actions)
    val list = rememberLazyListState()
    example.hq.spike.ui.shell.ReselectEffect(Place.Chat, list, readsAgain = false)
    val away by remember { derivedStateOf { list.firstVisibleItemIndex > LATEST_AFTER } }
    val scope = rememberCoroutineScope()
    LaunchedEffect(state.scrollToBottom) { if (state.scrollToBottom > 0) list.animateScrollToItem(0) }
    LaunchedEffect(state.live) { if (state.live != null && list.firstVisibleItemIndex <= LATEST_AFTER) list.scrollToItem(0) }
    LaunchedEffect(list, state.hasOlder, state.threadId) {
        snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }
            .collect { (last, total) -> if (last != null && last >= total - OLDER_AHEAD) actions.onLoadOlder() }
    }
    Box(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom),
        ) {
            // Messages waiting on the phone sit below a reply that is still being written: they go after it.
            items(waitingFirst, key = { it.id }) { m -> MessageItem(m, state, actions, blocks) }
            if (state.failed && state.live == null) item(key = "failed") { FailedCard(actions.onRetry) }
            state.live?.let { item(key = "live") { LiveReplyBubble(it, blocks) } }
            items(newestFirst, key = { it.id }) { m -> MessageItem(m, state, actions, blocks) }
        }
        if (away) LatestPill(Modifier.align(Alignment.BottomCenter).padding(bottom = 12.dp)) { scope.launch { list.animateScrollToItem(0) } }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun MessageItem(m: UiMessage, state: ChatUiState, actions: ChatActions, blocks: BlockActions) {
    // Reply and star need the server's id, which a message still on its way does not have yet.
    val saved = !m.id.startsWith("local-") && !m.sending && !m.queued
    Column(
        Modifier.swipeToReply(saved && state.editing == null) { actions.onReply(m.id) }.combinedClickable(
            interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = null,
            onLongClickLabel = "Message actions", onClick = {}, onLongClick = { if (!m.sending && !m.queued) actions.onLongPress(m.id) },
        ),
    ) {
        MarkLine(m, m.replyTo?.let { id -> state.messages.firstOrNull { it.id == id } })
        if (m.speaker == Speaker.User) {
            UserBubble(
                m.text, m.sending || m.queued, m.files, actions.onOpenFile,
                spoken = m.spoken,
                sendStatus = MessageSendState.statusFor(state.messages, m.id, offline = state.offline, running = state.running),
                onRetrySend = { actions.onRetrySend(m.id) },
                onRemove = { actions.onRemoveQueued(m.id) },
                refused = m.refused,
            )
        } else {
            ReplyBubble(m, blocks)
        }
    }
}

/** Shown when the list is scrolled up: one tap returns to the newest message. */
@Composable
private fun LatestPill(modifier: Modifier, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 36.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CircleShape).clickable(role = Role.Button, onClick = onClick).padding(start = 14.dp, end = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(stringResource(R.string.chat_latest), style = HqType.ToolLine, color = Mts.Ink)
        Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp), tint = Mts.Ink)
    }
}

private const val LATEST_AFTER = 2
private const val OLDER_AHEAD = 3

private fun iconFor(group: String): ImageVector = when (group) {
    "tasks" -> HqIcons.Tasks
    "notes" -> HqIcons.Notes
    else -> HqIcons.Spark
}

@Composable
private fun EmptyChat(suggestions: List<Suggestion>, onPick: (String) -> Unit, choices: Boolean, onFewer: (String) -> Unit, onNever: (String) -> Unit) {
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom)) {
        Image(painterResource(R.drawable.hq_mark), null, Modifier.size(56.dp).alpha(0.8f), contentScale = ContentScale.Fit)
        Column {
            Text(stringResource(R.string.chat_what_would_you_like), style = HqType.H2, color = Mts.Ink)
            Text(stringResource(R.string.chat_hq_can_read_your), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(top = 4.dp))
        }
        suggestions.take(Suggestions.MAX).forEach { s -> SuggestionChip(iconFor(s.group), Suggestions.cap(s.label), s.id.takeIf { choices && it.isNotEmpty() }, onFewer, onNever) { onPick(s.text) } }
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
    AttentionOrInline(if (notice.action != null) AttentionKind.UndoSnackbar else AttentionKind.Snackbar, rememberAttentionKey(), modifier.navigationBarsPadding(), actions.onDismissNotice, restartOn = notice, timeoutMs = notice.timeoutMs) { m -> SnackbarRow(notice.text, notice.action, actions.onUndo, m) }
}

