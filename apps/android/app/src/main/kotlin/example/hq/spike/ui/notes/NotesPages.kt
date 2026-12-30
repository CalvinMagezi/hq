package example.hq.spike.ui.notes

import androidx.compose.foundation.layout.widthIn
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.DisposableEffect
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import example.hq.spike.R
import example.hq.spike.data.suiteKindOf
import example.hq.spike.ui.shell.ConfirmCopy
import example.hq.spike.ui.shell.ConfirmDialog
import example.hq.spike.ui.chat.blocks.Block
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.ui.chat.ExportActions
import example.hq.spike.ui.chat.ExportOverlay
import example.hq.spike.ui.chat.NoteAsks
import example.hq.spike.ui.chat.NoteMenuActions
import example.hq.spike.ui.chat.NoteMenuSheet
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.Blocks
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.chat.blocks.NoteText
import androidx.compose.foundation.lazy.itemsIndexed
import example.hq.spike.ui.chat.blocks.BlockView
import example.hq.spike.ui.chat.blocks.blockGap
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.ui.chat.blocks.parseBlocks
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.consumeTouches
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

private val SmallText = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/** The pages pushed over Notes, one at a time, with the note menu, the export steps and the line at the bottom. */
@Composable
fun NotesOverlays(ui: NotesUi, actions: NotesActions, ask: NoteAskHooks = NoteAskHooks(), onTopicChat: (example.hq.spike.data.TopicRef) -> Unit = {}, onExplainNote: (String, String) -> Unit = { _, _ -> }, onAskHq: (List<Pair<String, String>>) -> Unit) {
    val top = ui.top
    if (top != null) {
        BackHandler(onBack = actions.onBack)
        Box(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding()) {
            when (top) {
                is NotesRoute.Reader -> ReaderPage(ui, actions, ask, onAskHq)
                is NotesRoute.Folder -> FolderPage(ui, actions)
                is NotesRoute.Write -> ui.write?.let { WritePage(it, ui.folders, actions) }
                is NotesRoute.Trash -> TrashPage(ui, actions)
                is NotesRoute.Health -> HealthPage(ui, actions)
                is NotesRoute.Starred -> StarredPage(ui, actions)
                is NotesRoute.Pins -> PinsPage(ui, actions)
                is NotesRoute.Topic -> AreaPage(ui, actions, onTopicChat)
            }
        }
    }
    // The path bar's down arrow, over whichever page opened it. Drawn after the page, so Back closes it first.
    PathSheetHost(ui, actions)
    ui.topicPick?.let { TopicPickSheet(it, actions) }
    val ready = ui.reader as? ReaderPhase.Ready
    if (ui.menu && ready != null && top is NotesRoute.Reader) {
        NoteMenuSheet(
            ready.note,
            NoteMenuActions(
                onClose = { actions.onMenu(false) }, onTogglePin = actions.onTogglePin, onAsk = null, onMakeTask = actions.onMakeTask,
                onExplain = if (ui.canExplain) { { actions.onMenu(false); onExplainNote(ready.note.path, ready.note.title) } } else null,
                onExport = actions.onExport, onNotice = actions.onNotice, onDelete = actions.onDelete, onAbout = actions.onAbout,
            ),
        )
    }
    ui.about?.takeIf { top is NotesRoute.Reader }?.let { NoteAboutSheet(it, actions) }
    ui.export?.let { ExportOverlay(it, ExportActions(actions.onExportFormat, actions.onExportClose, actions.onExportAgain, actions.onNotice)) }
    val undoLine = when (ui.pending) {
        PendingUndo.None -> null
        is PendingUndo.TaskAdded -> stringResource(R.string.vault_task_added)
        is PendingUndo.NoteDeleted -> stringResource(R.string.note_deleted)
        is PendingUndo.NoteMoved -> stringResource(R.string.vault_note_moved)
        is PendingUndo.TopicChange -> stringResource(R.string.vault_topic_changed)
    }
    if (undoLine != null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
            example.hq.spike.ui.shell.UndoSnackbar(undoLine, actions.onUndoDelete, Modifier.navigationBarsPadding(), actions.onUndoExpire)
        }
    }
    ui.notice?.let { NotesSnack(it.text, actions.onDismissNotice, Modifier.fillMaxSize()) }
}

@Composable
private fun PathSheetHost(ui: NotesUi, actions: NotesActions) {
    val sheet = ui.pathSheet ?: return
    when (val top = ui.top) {
        is NotesRoute.Folder -> PathSheet(sheet, ui.folder?.path ?: top.path, null, actions)
        is NotesRoute.Reader -> {
            val note = (ui.reader as? ReaderPhase.Ready)?.note ?: return
            PathSheet(sheet, VaultNav.folderOf(note.path), note, actions)
        }
        else -> Unit
    }
}

@Composable
private fun NotesSnack(text: String, onDismiss: () -> Unit, modifier: Modifier) {
    example.hq.spike.ui.shell.AttentionOrInline(example.hq.spike.ui.shell.AttentionKind.Snackbar, example.hq.spike.ui.shell.rememberAttentionKey(), modifier, onDismiss, restartOn = text) { m ->
        Box(m, contentAlignment = Alignment.BottomCenter) { example.hq.spike.ui.shell.SnackbarRow(text, null, {}, Modifier.navigationBarsPadding()) }
    }
}

/** Back, a title with a line of context under it, and whatever the page puts at the end. At large text the end moves under a title that needs the room, so nothing is squeezed out. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun TopBar(title: String, crumb: String?, onBack: () -> Unit, backLabel: String? = null, trailing: @Composable () -> Unit = {}) {
    val large = androidx.compose.ui.platform.LocalDensity.current.fontScale >= VaultRules.LARGE_TEXT_SCALE
    @Composable
    fun heading(modifier: Modifier) {
        Column(modifier.padding(start = 4.dp)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink, maxLines = if (large) 3 else 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(end = 8.dp))
            if (!crumb.isNullOrBlank()) Text(crumb, style = HqType.Caption, color = Mts.InkMuted, maxLines = if (large) 2 else 1, overflow = TextOverflow.Ellipsis)
        }
    }
    if (large) {
        // A short title ("New note") keeps the buttons beside it; a long one sends them to a line of their own, in line with the text below.
        androidx.compose.foundation.layout.FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = 4.dp), horizontalArrangement = Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            Row(Modifier.heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                BackButton(backLabel, onBack)
                heading(Modifier.weight(1f, fill = false))
            }
            Row(Modifier.padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) { trailing() }
        }
    } else {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            BackButton(backLabel, onBack)
            heading(Modifier.weight(1f))
            trailing()
        }
    }
}

/** The arrow; on a note the chat opened, the arrow and the word Chat in one target that goes back to the thread. */
@Composable
private fun BackButton(label: String?, onBack: () -> Unit) {
    if (label == null) {
        IconAction(HqIcons.ArrowBack, stringResource(R.string.notify_back), iconSize = 24.dp, onClick = onBack)
        return
    }
    val words = stringResource(R.string.vault_back_to_chat)
    Row(
        Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = onBack).semantics(mergeDescendants = true) { contentDescription = words }.padding(start = 8.dp, end = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.ArrowBack, null, Modifier.size(24.dp), tint = Mts.Ink)
        Text(label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1)
    }
}

@Composable
private fun GreenPill(label: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) {
    Box(
        modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (enabled) Mts.BrandGreen else Mts.Surface200).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 20.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = if (enabled) Mts.OnGreen else Mts.InkMuted) }
}

// ---------------------------------------------------------------- reading

@Composable
private fun ReaderPage(ui: NotesUi, actions: NotesActions, ask: NoteAskHooks, onAskHq: (List<Pair<String, String>>) -> Unit) {
    when (val phase = ui.reader) {
        is ReaderPhase.Ready -> {
            val nearby = ui.nearby
            val beside = remember(nearby, ui.sort, phase.note.path) {
                if (nearby == null || nearby.path != VaultNav.folderOf(phase.note.path)) Neighbours(null, null)
                else VaultNav.neighbours(phase.note.path, VaultNav.sorted(nearby.notes, nearby.mtimes, ui.sort))
            }
            ReaderReady(phase, actions, ask, ui.chatBack, beside) { onAskHq(listOf(phase.note.path to phase.note.title)) }
        }
        ReaderPhase.Loading -> Column { TopBar(stringResource(R.string.quick_note_body), null, actions.onBack); Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Spinner(32) } }
        ReaderPhase.Gone -> GonePage(ui, actions)
        ReaderPhase.Failed -> Column {
            TopBar(stringResource(R.string.quick_note_body), null, actions.onBack)
            Column(Modifier.fillMaxSize().padding(horizontal = 32.dp), verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(stringResource(R.string.notes_hq_is_not_running_2), style = HqType.H2, color = Mts.Ink, textAlign = TextAlign.Center)
                Text(stringResource(R.string.notes_the_note_will_open), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
                GreenPill(stringResource(R.string.notice_action_try_again), Modifier.padding(top = 8.dp), onClick = actions.onReload)
            }
        }
    }
}

@Composable
private fun ReaderReady(phase: ReaderPhase.Ready, actions: NotesActions, ask: NoteAskHooks, chatBack: Boolean, beside: Neighbours, onAsk: () -> Unit) {
    val note = phase.note
    val blocks = remember(note.body) { parseBlocks(NoteText.withoutFrontmatter(note.body)) }
    val copied = stringResource(R.string.chat_copied)
    val handlers = remember(actions, copied) { BlockActions(onOpenNote = actions.onOpenNote, onCopied = { actions.onNotice(copied) }) }
    val revision = remember(note.path) { androidx.compose.runtime.mutableIntStateOf(0) }
    // Another writer changed the note (the reader was reloaded quietly): sheets, tiles and plots ask hq again.
    var seen by remember(note.path) { mutableStateOf(note.hash) }
    LaunchedEffect(note.hash) { if (note.hash != seen) { seen = note.hash; revision.intValue++ } }
    val kind = remember(note.body) { suiteKindOf(note.body) }
    androidx.compose.runtime.CompositionLocalProvider(
        example.hq.spike.ui.chat.blocks.LocalNoteFolder provides note.path.substringBeforeLast('/', ""),
        example.hq.spike.ui.chat.blocks.LocalNotePath provides note.path,
        example.hq.spike.ui.chat.blocks.LocalBlocksRevision provides revision,
    ) {
    var blocksOpen by remember(note.path) { mutableStateOf(false) }
    var commentsOpen by remember(note.path) { mutableStateOf(false) }
    // Reading down hides the foot of the page (previous/next and the Ask HQ dock); a pull back up, the top of the note, or a draft brings it back.
    val chrome = remember(note.path) { ReadingChrome() }
    val spot = remember(note.path) { actions.scrollOf(note.path) }
    val list = rememberLazyListState(spot?.first ?: 0, spot?.second ?: 0)
    val atTop by remember(list) { androidx.compose.runtime.derivedStateOf { list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0 } }
    val footShown = chrome.shown || atTop
    // Path, the row of ways to work on the note, topics, tags and why it exists: they scroll away with the note instead of sitting over it.
    val header: @Composable () -> Unit = {
        PathBar(VaultNav.folderOf(note.path), lastIsCurrent = false, onOpen = actions.onOpenFolder, onSheet = { actions.onPathSheet(true) })
        ReaderHeader(note, actions, onAsk, ask.onOpenTurn, onBlocks = { blocksOpen = true }, onComments = if (kind != null) { { commentsOpen = true } } else null)
    }
    Column(Modifier.fillMaxSize()) {
        TopBar(note.title, phase.edited.ifBlank { null }, actions.onBack, if (chatBack) stringResource(R.string.place_chat) else null) {
            GreenPill(stringResource(R.string.note_editor_edit), Modifier.padding(end = 4.dp), onClick = actions.onEdit)
            IconAction(HqIcons.MoreVertical, stringResource(R.string.tasks_more), iconSize = 24.dp) { actions.onMenu(true) }
        }
        if (VaultRules.markOf(note.review) == ReviewMark.Changed) ChangedBar(actions.onAbout, actions.onKeep)
        suiteSourceOf(note.body)?.let { SuiteBar(it, actions.onNotice, actions.onReload) }
        if (blocksOpen) {
            HoldReload(actions.onHoldReload)
            DocBlocksEditor(note.path) { changed -> blocksOpen = false; if (changed) actions.onReload() }
        }
        if (commentsOpen) {
            HoldReload(actions.onHoldReload)
            CommentsDialog(note.path) { commentsOpen = false }
        }
        if (kind == "slides") {
            header()
            SlidesView(note.path, note.hash, actions.onNotice, actions.onHoldReload, Modifier.weight(1f))
        } else {
            val listen = remember(chrome) { chrome.connection }
            // Lazy, so a long note opens by drawing the screenful in view, not every block of it.
            SelectionContainer(Modifier.weight(1f).nestedScroll(listen)) { NoteBody(note.path, blocks, handlers, note.truncated, actions, list, header) }
        }
        AnimatedVisibility(footShown) { NeighbourRow(beside, actions.onStep) }
        // The question goes to the chat thread in use with this note attached; the answer comes back as a card above the field.
        NoteAskDock(NoteAsks.cardFor(ask.cards, note.path), onAsk = { q -> ask.onAsk(note.path, note.title, q) }, onOpenChat = ask.onOpenChat, collapsed = !footShown)
    }
    }
}

/**
 * HQ changed this note and the owner has not looked: one thin bar. Keep accepts it. See before opens About this note, which
 * shows the earlier text with Put it back when HQ kept it.
 */
@Composable
private fun ChangedBar(onSeeBefore: () -> Unit, onKeep: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(Mts.Surface100).padding(start = 16.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(stringResource(R.string.vault_hq_changed), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f).padding(vertical = 8.dp))
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onSeeBefore).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.note_see_before), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onKeep).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.vault_keep), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}

/**
 * One row under the path, scrolling sideways: Ask HQ, the two ways to work on the note, the topics it is in, a way to add another, and the tags as
 * read-only chips (each one starts a search with that tag). Then the line that says why the note exists. It is the first thing in the note's list, so it
 * scrolls away as the reader goes down instead of holding three rows over the text.
 */
@Composable
private fun ReaderHeader(note: NoteSheet, actions: NotesActions, onAsk: () -> Unit, onOpenTurn: (String) -> Unit, onBlocks: () -> Unit, onComments: (() -> Unit)?) {
    val openSearch = example.hq.spike.ui.shell.LocalOpenSearch.current
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            ReaderChip(HqIcons.Spark, stringResource(R.string.notes_ask_hq), Mts.BrandBlue, onAsk)
            androidx.compose.material3.TextButton(onBlocks, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.docblocks_open), style = HqType.BodySm, color = Mts.BrandBlue, maxLines = 1) }
            if (onComments != null) androidx.compose.material3.TextButton(onComments, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.comments_open), style = HqType.BodySm, color = Mts.BrandBlue, maxLines = 1) }
            // The topics this note is in, and a way to add it to another. Both wait for HQ to say it has topics on.
            note.topics?.let { inTopics ->
                inTopics.forEach { t -> TopicChip(t) { actions.onOpenTopic(t) } }
                AddTopicChip { actions.onTopicPick(note.path, false) }
            }
            note.tags.forEach { tag ->
                val label = "#" + tag.trimStart('#')
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = stringResource(R.string.vault_search_tag, label)) { openSearch(example.hq.spike.ui.search.SearchStart(example.hq.spike.ui.search.SearchScope.Notes, null, tag.trimStart('#'), tag = tag.trimStart('#'))) }, contentAlignment = Alignment.Center) {
                    Text(label, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, modifier = Modifier.clip(CircleShape).background(Mts.Surface100).padding(horizontal = 12.dp, vertical = 6.dp))
                }
            }
        }
        note.why?.takeIf { it.isNotBlank() }?.let { why ->
            // A note a chat turn wrote leads back to that turn; one a task or an import wrote has nothing to open.
            val turn = note.turn
            val open = if (turn == null) Modifier else Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = stringResource(R.string.vault_why_open)) { onOpenTurn(turn) }
            Box(open.padding(horizontal = 16.dp), contentAlignment = Alignment.CenterStart) {
                Text(why, style = HqType.Caption, color = if (turn == null) Mts.InkMuted else Mts.BrandBlue, modifier = Modifier.padding(top = 2.dp, bottom = 4.dp))
            }
        }
    }
}

/** Drawn 40 high as the board has it; the touch target around it is 48. */
@Composable
private fun ReaderChip(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, tint: Color, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onClick), contentAlignment = Alignment.Center) {
        Row(
            Modifier.heightIn(min = 40.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(icon, null, Modifier.size(18.dp), tint = tint)
            Text(label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1)
        }
    }
}

/** Only top and bottom: the header uses the full width, and each block carries its own 16 dp at the sides. */
private val ReaderPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 32.dp)
private val ReaderSide = 16.dp

@Composable
private fun NoteBody(path: String, blocks: List<Block>, handlers: BlockActions, truncated: Boolean, actions: NotesActions, list: androidx.compose.foundation.lazy.LazyListState, header: @Composable () -> Unit) {
    DisposableEffect(path) { onDispose { actions.onScrolled(path, list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset) } }
    LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = ReaderPadding) {
        item(key = "header") { androidx.compose.foundation.text.selection.DisableSelection { Column { header() } } }
        itemsIndexed(blocks) { i, block -> Box(Modifier.padding(start = ReaderSide, end = ReaderSide, top = blockGap(blocks, i) + if (i == 0) 8.dp else 0.dp)) { BlockView(block, handlers) } }
        if (truncated) item { Text(stringResource(R.string.notes_this_note_is_long), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = ReaderSide, end = ReaderSide, top = 12.dp)) }
    }
}

/** A pinned note, a chip or a link that points at a note that is not there any more. */
@Composable
private fun GonePage(ui: NotesUi, actions: NotesActions) {
    val path = (ui.top as? NotesRoute.Reader)?.path.orEmpty()
    val openSearch = example.hq.spike.ui.shell.LocalOpenSearch.current
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.quick_note_body), null, actions.onBack)
        Column(Modifier.fillMaxSize().padding(horizontal = 32.dp), verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically), horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.size(72.dp).background(Mts.Surface200, RoundedCornerShape(20.dp)), contentAlignment = Alignment.Center) { Icon(HqIcons.Warning, null, Modifier.size(34.dp), tint = Mts.Amber) }
            Text(stringResource(R.string.notes_this_note_is_not), style = HqType.H2, color = Mts.Ink, textAlign = TextAlign.Center)
            val known = path != UNKNOWN_NOTE
            Text(stringResource(R.string.notes_gone_moved_or_deleted), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
            if (known) Text(path.removePrefix("Notebooks/"), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
            if (known) Box(Modifier.padding(top = 8.dp)) {
                Row(
                    Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.BrandGreen).clickable(role = Role.Button) { actions.onBack(); openSearch(example.hq.spike.ui.search.SearchStart(example.hq.spike.ui.search.SearchScope.Notes, null, example.hq.spike.ui.chat.blocks.NoteRefs.title(path))) }.padding(horizontal = 24.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
                ) { Icon(HqIcons.Search, null, Modifier.size(20.dp), tint = Mts.OnGreen); Text(stringResource(R.string.notes_search_for_it), style = HqType.BodySmBold, color = Mts.OnGreen) }
            }
            Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = actions.onBack).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.notes_go_to_notes), style = HqType.BodySmBold, color = Mts.BrandBlue) }
        }
    }
}

// ---------------------------------------------------------------- folder

@Composable
private fun FolderPage(ui: NotesUi, actions: NotesActions) {
    val view = ui.folder ?: return
    val openSearch = example.hq.spike.ui.shell.LocalOpenSearch.current
    val vault = stringResource(R.string.place_notes)
    val name = if (view.path == VaultNav.ROOT) vault else view.path.substringAfterLast('/')
    val notes = remember(view.notes, view.mtimes, ui.sort) { VaultNav.sorted(view.notes, view.mtimes, ui.sort) }
    // An HQ that sends no times can only list A to Z, so the order chips are left out.
    val timed = view.mtimes.isNotEmpty()
    Column(Modifier.fillMaxSize()) {
        TopBar(name, null, actions.onBack)
        PathBar(view.path, lastIsCurrent = true, onOpen = actions.onOpenFolder, onSheet = { actions.onPathSheet(true) })
        FolderTopicChips(view.path, view.topics, actions)
        Box(Modifier.weight(1f)) {
            val list = androidx.compose.foundation.lazy.rememberLazyListState()
            LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
                item {
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 52.dp).clickable(role = Role.Button) { openSearch(example.hq.spike.ui.search.SearchStart(example.hq.spike.ui.search.SearchScope.Notes, view.path.removePrefix("Notebooks/"))) }.padding(horizontal = 16.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(HqIcons.Search, null, Modifier.size(20.dp), tint = Mts.InkMuted)
                        Text(stringResource(R.string.vault_search_in_folder), style = HqType.Body, color = Mts.InkMuted)
                    }
                }
                if (view.folders.isNotEmpty()) { item { SectionLabel(stringResource(R.string.notes_folders), view.folders.size) }; item { SubFolders(view.folders, actions.onOpenFolder) } }
                if (notes.isNotEmpty()) item { SectionLabel(stringResource(if (timed && ui.sort == FolderSort.Newest) R.string.vault_notes_newest else R.string.notes_a_to_z), notes.size) }
                if (timed && notes.size > 1) item { SortRow(ui.sort, actions.onSort) }
                if (view.loading) item { Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { Spinner(28) } }
                if (view.failed) item(key = "unanswered") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.notes_folder_offline_line), actions.onRetryFolder) }
                items(notes, key = { it }) { path ->
                    example.hq.spike.ui.notes.NoteRow(example.hq.spike.data.HqClient.NoteItem(path, NoteRefs.title(path), "", view.mtimes[path].orEmpty(), false), showTrail = false) { actions.onOpenNote(path) }
                }
                if (!view.loading && !view.failed && view.notes.isEmpty() && view.folders.isEmpty()) item { Text(stringResource(R.string.notes_nothing_in_this_folder), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
            }
            example.hq.spike.ui.shell.NewButton(stringResource(R.string.notes_new_here), list, Modifier.align(Alignment.BottomEnd).padding(16.dp)) { actions.onNew(view.path) }
        }
    }
}

@Composable
private fun SubFolders(folders: List<Pair<String, Int>>, onOpen: (String) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.padding(start = 16.dp, top = 4.dp, end = 16.dp, bottom = 8.dp).fillMaxWidth().clip(shape).background(Mts.Surface100)) {
        folders.forEachIndexed { i, (path, count) ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button) { onOpen(path) }.drawBehind { if (i > 0) drawLine(Mts.Hairline, Offset(0f, 0f), Offset(size.width, 0f), 1.dp.toPx()) }.padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(HqIcons.Folder, null, Modifier.size(24.dp), tint = Mts.Ink)
                Text(path.substringAfterLast('/'), style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                Text("$count", style = HqType.BodySm, color = Mts.InkMuted)
                Icon(HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun TrashPage(ui: NotesUi, actions: NotesActions) {
    val trash = ui.trash
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.notes_trash), null, actions.onBack)
        LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
            item {
                Text(stringResource(R.string.trash_intro, trash.retentionDays), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            }
            if (trash.failed) {
                item { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.trash_load_failed), actions.onRetryTrash) }
            } else if (!trash.loaded) {
                item { Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { Spinner(28) } }
            } else if (trash.items.isEmpty()) {
                item { Text(stringResource(R.string.trash_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
            }
            items(trash.items, key = { it.trashPath }) { item ->
                val name = item.originalPath.substringAfterLast('/').removeSuffix(".md")
                val trail = NoteRefs.folderTrail(item.originalPath).ifEmpty { stringResource(R.string.notes_your_notes) }
                val left = if (item.daysLeft > 0) pluralStringResource(R.plurals.trash_days_left, item.daysLeft, item.daysLeft) else stringResource(R.string.trash_last_day)
                val line = stringResource(R.string.trash_line, trail, item.trashedOn) + " · " + left + if (item.byHq) " · " + stringResource(R.string.vault_trash_by_hq) else ""
                val isOpen = item.trashPath in trash.open
                val isBusy = item.trashPath in trash.busy
                Column(
                    Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                ) {
                    Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(line, style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(top = 2.dp))
                    Row(
                        Modifier.padding(top = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { actions.onToggleTrashed(item.trashPath) }.padding(horizontal = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(stringResource(if (isOpen) R.string.trash_hide else R.string.trash_view), style = HqType.BodySmBold, color = Mts.BrandBlue)
                        }
                        Box(
                            Modifier.heightIn(min = 48.dp).clickable(enabled = !isBusy, role = Role.Button) { actions.onRestore(item.trashPath) }.padding(horizontal = 8.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(stringResource(R.string.trash_restore), style = HqType.BodySmBold, color = if (isBusy) Mts.InkMuted else Mts.BrandBlue)
                        }
                    }
                    if (isOpen) {
                        val text = trash.open[item.trashPath]
                        if (text != null) {
                            Text(text, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.padding(top = 8.dp))
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- writing

@Composable
private fun WritePage(w: WriteState, folders: List<String>, actions: NotesActions) {
    BackHandler(onBack = actions.onBack)
    val focus = LocalFocusManager.current
    Column(Modifier.fillMaxSize().imePadding()) {
        TopBar(if (w.isNew) stringResource(R.string.quick_note_title) else w.title, null, actions.onBack) {
            if (!w.isNew) IconAction(HqIcons.Eye, stringResource(if (w.preview) R.string.note_editor_edit else R.string.note_editor_preview), iconSize = 24.dp, onClick = actions.onPreview)
            GreenPill(stringResource(R.string.quick_note_save), Modifier.padding(end = 8.dp), enabled = w.status != SaveStatus.Saving, onClick = actions.onSave)
        }
        // A new note says nothing until there is something to say: a Save on its way, or one that failed.
        if (!w.isNew || w.status == SaveStatus.Saving || w.status == SaveStatus.Failed) StatusLine(w.status)
        w.conflict?.let { ChangedCard(it, actions) }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 16.dp, top = 8.dp, end = 16.dp)) {
            if (w.isNew) {
                BasicTextField(
                    value = w.title, onValueChange = actions.onTitle, textStyle = HqType.H2.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink), modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                    decorationBox = { inner -> Box(contentAlignment = Alignment.CenterStart) { if (w.title.isEmpty()) Text(stringResource(R.string.notes_title), style = HqType.H2, color = Mts.InkMuted); inner() } },
                    keyboardOptions = HqKeyboard.Sentences,
                )
                Row(
                    Modifier.padding(top = 8.dp, bottom = 12.dp).heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button) { actions.onChooseFolder(true) }.padding(horizontal = 14.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(HqIcons.Folder, null, Modifier.size(18.dp), tint = Mts.Ink)
                    // Weighted, so a long folder ends in dots and leaves the arrow its room.
                    Text(stringResource(R.string.notes_saving_to, w.folder.removePrefix("Notebooks/")), style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    Icon(HqIcons.ChevronDown, null, Modifier.size(16.dp), tint = Mts.Ink)
                }
                Box(Modifier.fillMaxWidth().padding(bottom = 12.dp).drawBehind { drawLine(Mts.Hairline, Offset(0f, 0f), Offset(size.width, 0f), 1.dp.toPx()) })
            }
            if (w.preview) {
                val blocks = remember(w.text.text) { parseBlocks(w.text.text) }
                Blocks(blocks, remember { BlockActions() })
            } else {
                BasicTextField(
                    value = w.text, onValueChange = actions.onText, textStyle = HqType.Body.copy(color = Mts.Ink, lineHeight = 26.sp), cursorBrush = SolidColor(Mts.BrandGreen), visualTransformation = MarkdownTransformation,
                    modifier = Modifier.fillMaxWidth().heightIn(min = 240.dp),
                    decorationBox = { inner -> Box { if (w.text.text.isEmpty()) Text(stringResource(R.string.notes_start_writing), style = HqType.Body.copy(lineHeight = 26.sp), color = Mts.InkMuted); inner() } },
                    keyboardOptions = HqKeyboard.Sentences,
                )
            }
        }
        if (!w.preview) FormatBar(w, actions) { focus.clearFocus() }
    }
    if (w.chooser) FolderChooser(w, folders, actions)
    if (w.leaving) LeaveDialog(w.leaveName, actions)
}

/** The save HQ refused: the note changed elsewhere, so the owner picks what happens to their text. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChangedCard(c: Conflict, actions: NotesActions) {
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).border(1.dp, Mts.Amber, RoundedCornerShape(12.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Warning, null, Modifier.size(20.dp), tint = Mts.Amber)
            Text(stringResource(R.string.notes_changed_elsewhere), style = HqType.BodyBold, color = Mts.Ink)
        }
        c.by?.let { Text(stringResource(R.string.notes_changed_by, it), style = HqType.BodySm, color = Mts.InkMuted) }
        c.theirs?.let { Text(it.ifBlank { stringResource(R.string.notes_their_version_empty) }, style = HqType.BodySm, color = Mts.Ink, maxLines = 12, overflow = TextOverflow.Ellipsis) }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (c.theirs == null) Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(enabled = !c.busy, role = Role.Button, onClick = actions.onSeeTheirs).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.notes_see_theirs), style = HqType.BodySmBold, color = Mts.Ink) }
            Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Ink).clickable(enabled = !c.busy, role = Role.Button, onClick = actions.onKeepBoth).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.notes_keep_both), style = HqType.BodySmBold, color = Mts.Surface000) }
        }
    }
}

@Composable
private fun StatusLine(status: SaveStatus) {
    val (text, color) = when (status) {
        SaveStatus.Saved -> stringResource(R.string.note_save_saved) to Mts.InkMuted
        SaveStatus.Unsaved -> stringResource(R.string.note_save_unsaved) to Mts.Amber
        SaveStatus.Saving -> stringResource(R.string.note_save_saving) to Mts.InkMuted
        SaveStatus.Failed -> stringResource(R.string.notes_save_failed) to Mts.DangerText
    }
    Row(Modifier.padding(start = 20.dp, bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (status == SaveStatus.Unsaved) Box(Modifier.size(8.dp).background(Mts.Amber, CircleShape))
        Text(text, style = HqType.Caption, color = color)
    }
}

@Composable
private fun FormatBar(w: WriteState, actions: NotesActions, onDone: () -> Unit) {
    fun edit(change: (androidx.compose.ui.text.input.TextFieldValue) -> androidx.compose.ui.text.input.TextFieldValue) = actions.onText(change(w.text))
    Row(Modifier.fillMaxWidth().background(Mts.Surface100).drawBehind { drawLine(Mts.Hairline, Offset.Zero, Offset(size.width, 0f), 1.dp.toPx()) }, verticalAlignment = Alignment.CenterVertically) {
        // The keys share the room beside "Done": on a narrow screen they close up instead of cutting the last one off.
        Row(Modifier.weight(1f)) {
            val key = Modifier.weight(1f, fill = false)
            Key(stringResource(R.string.notes_fmt_heading), key, { edit(example.hq.spike.ui.notes.MarkdownEditing::heading) }) { Text("H", style = HqType.BodyBold.copy(fontSize = 18.sp), color = Mts.Ink) }
            Key(stringResource(R.string.notes_fmt_bold), key, { edit { example.hq.spike.ui.notes.MarkdownEditing.wrap(it, "**") } }) { Text("B", style = HqType.BodyBold.copy(fontSize = 18.sp), color = Mts.Ink) }
            Key(stringResource(R.string.notes_fmt_italic), key, { edit { example.hq.spike.ui.notes.MarkdownEditing.wrap(it, "*") } }) { Text("I", style = HqType.BodyBold.copy(fontSize = 18.sp, fontStyle = FontStyle.Italic, fontWeight = FontWeight.Normal), color = Mts.Ink) }
            Key(stringResource(R.string.notes_fmt_bullets), key, { edit { example.hq.spike.ui.notes.MarkdownEditing.prefixLines(it, "- ") } }) { Icon(HqIcons.List, null, Modifier.size(22.dp), tint = Mts.Ink) }
            Key(stringResource(R.string.notes_fmt_checklist), key, { edit { example.hq.spike.ui.notes.MarkdownEditing.prefixLines(it, "- [ ] ") } }) { Icon(HqIcons.Tasks, null, Modifier.size(22.dp), tint = Mts.Ink) }
            Key(stringResource(R.string.notes_fmt_link), key, { edit(example.hq.spike.ui.notes.MarkdownEditing::link) }) { Icon(HqIcons.Link, null, Modifier.size(22.dp), tint = Mts.Ink) }
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onDone).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.safe_done_button), style = HqType.BodySmBold, color = Mts.BrandBlue) }
    }
}

@Composable
private fun Key(label: String, modifier: Modifier, onClick: () -> Unit, content: @Composable () -> Unit) {
    Box(modifier.widthIn(max = 48.dp).fillMaxWidth().height(48.dp).clickable(role = Role.Button, onClickLabel = label, onClick = onClick).semantics { contentDescription = label }, contentAlignment = Alignment.Center) { content() }
}

@Composable
private fun FolderChooser(w: WriteState, folders: List<String>, actions: NotesActions) {
    var find by remember { mutableStateOf("") }
    val all = (listOf(INBOX) + folders).distinct().let { if (w.folder in it) it else it + w.folder }
    val shown = all.filter { find.isBlank() || it.contains(find, ignoreCase = true) }
    SheetFrame({ actions.onChooseFolder(false) }, top = 250.dp) {
        Text(stringResource(R.string.notes_save_to), style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        val shape = RoundedCornerShape(24.dp)
        BasicTextField(
            value = find, onValueChange = { find = it }, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp).fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 11.dp),
            decorationBox = { inner -> Box { if (find.isEmpty()) Text(stringResource(R.string.notes_find_a_folder), style = HqType.Body, color = Mts.InkMuted); inner() } },
            keyboardOptions = HqKeyboard.Search,
            keyboardActions = HqKeyboard.searchActions(),
        )
        LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
            items(shown, key = { it }) { folder ->
                val selected = folder == w.folder
                val depth = folder.removePrefix("Notebooks/").count { it == '/' }
                Row(
                    Modifier.padding(start = 8.dp + (depth * 16).dp, end = 8.dp).fillMaxWidth().heightIn(min = 64.dp).clip(RoundedCornerShape(16.dp)).then(if (selected) Modifier.background(Mts.Surface200) else Modifier)
                        .clickable(role = Role.Button) { actions.onPickFolder(folder) }.padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(HqIcons.Folder, null, Modifier.size(24.dp), tint = Mts.Ink)
                    Column(Modifier.weight(1f)) {
                        Text(folder.substringAfterLast('/'), style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        val sub = if (folder == INBOX) stringResource(R.string.notes_inbox_hint) else NoteRefs.folderTrail("$folder/x").substringBeforeLast(" › ", "")
                        if (sub.isNotBlank()) Text(sub, style = HqType.BodySm, color = Mts.InkMuted, maxLines = if (folder == INBOX) 2 else 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (selected) Icon(HqIcons.Check, null, Modifier.size(22.dp), tint = Mts.BrandGreen)
                }
            }
        }
    }
}

@Composable
private fun LeaveDialog(name: String, actions: NotesActions) {
    val context = androidx.compose.ui.platform.LocalContext.current
    ConfirmDialog(ConfirmCopy.leaveNote(context, name.ifBlank { context.getString(R.string.leave_note_fallback) }), onKeep = actions.onKeepEditing, onAct = actions.onDiscard, onExtra = actions.onSave)
}

/** The messages starred in the chat, newest first. A tap shows the whole message; a note it links to opens in the reader. */
@Composable
private fun StarredPage(ui: NotesUi, actions: NotesActions) {
    val view = ui.starred
    val copied = stringResource(R.string.chat_copied)
    val handlers = remember(actions, copied) { BlockActions(onOpenNote = actions.onOpenNote, onCopied = { actions.onNotice(copied) }) }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.vault_chat_starred), null, actions.onBack)
        when {
            !view.loaded -> Text(stringResource(R.string.vault_starred_loading), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            view.failed -> example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.vault_starred_failed), actions.onRetryStarred)
            view.items.isEmpty() -> Text(stringResource(R.string.vault_starred_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
                items(view.items, key = { it.messageId }) { item ->
                    val whole = view.open[item.messageId]
                    val who = stringResource(if (item.byYou) R.string.shelf_saved_you else R.string.shelf_saved_hq)
                    val age = NoteTime.short(item.createdAt).let { if (it == "now") "just now" else if (it.isEmpty()) "" else "$it ago" }
                    Column(
                        Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }.padding(horizontal = 16.dp),
                    ) {
                        Column(
                            Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button) { actions.onToggleStarred(item.messageId) }.padding(vertical = 12.dp),
                        ) {
                            Text(listOf(who, age).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.Caption, color = Mts.InkMuted)
                            if (whole == null) Text(item.preview, style = HqType.Body, color = Mts.Ink, maxLines = 4, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 2.dp))
                        }
                        if (whole != null) {
                            val text = remember(whole) { example.hq.spike.ui.chat.blocks.Attachments.split(whole).first }
                            example.hq.spike.ui.chat.blocks.ReplyBody(text, handlers, Modifier.padding(bottom = 12.dp))
                        }
                    }
                }
            }
        }
    }
}

/** What the notes check found, one thing to a row: the link or the notes, where, and a Fix or Open button. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun HealthPage(ui: NotesUi, actions: NotesActions) {
    val health = ui.health
    // Two identical broken links in one note are two rows, so note and text alone repeat.
    val keys = remember(health?.items) { ListKeys.unique(health?.items.orEmpty()) { it.note + "|" + it.text } }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.notes_health_page), null, actions.onBack)
        LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 96.dp)) {
            item { Text(stringResource(R.string.notes_health_intro), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
            if (health == null || health.problems == 0) {
                item { Text(stringResource(R.string.notes_health_all_good), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
            }
            if (health != null && (health.setAside > 0 || health.unfixable > 0)) {
                item {
                    // The sentence has its own line: beside two buttons it had room for one letter at large text.
                    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp)) {
                        val said = if (health.setAside > 0) pluralStringResource(R.plurals.notes_health_set_aside, health.setAside, health.setAside) else stringResource(R.string.notes_health_leave_alone_hint)
                        Text(said, style = HqType.BodySm, color = Mts.InkMuted)
                        FlowRow(Modifier.offset(x = (-8).dp)) {
                            if (health.setAside > 0) HealthButton(stringResource(R.string.notes_health_count_again), !ui.healthBusy) { actions.onHealthCountAgain() }
                            if (health.unfixable > 0) HealthButton(stringResource(R.string.notes_health_leave_alone), !ui.healthBusy) { actions.onHealthSetAside() }
                        }
                    }
                }
            }
            if (health != null && health.certain > 0) {
                item {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(pluralStringResource(R.plurals.notes_health_fix_count, health.certain, health.certain), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
                        HealthButton(stringResource(R.string.notes_health_fix), !ui.healthBusy) { actions.onHealthFix(emptyList()) }
                    }
                }
            }
            if (health != null) {
                itemsIndexed(health.items, key = { i, _ -> keys[i] }) { _, item ->
                    val trail = NoteRefs.folderTrail(item.note).ifEmpty { stringResource(R.string.notes_your_notes) }
                    Column(
                        Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
                            .padding(horizontal = 16.dp, vertical = 12.dp),
                    ) {
                        Text(item.text, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(trail, style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(top = 2.dp))
                        item.detail?.let { Text(stringResource(R.string.notes_health_did_you_mean, it), style = HqType.Caption, color = Mts.InkMuted) }
                        FlowRow(Modifier.offset(x = (-8).dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (item.fixId != null) {
                                val tier = stringResource(if (item.sure) R.string.notes_health_tier_a else R.string.notes_health_tier_b)
                                HealthButton(stringResource(R.string.notes_health_fix) + " (" + tier + ")", !ui.healthBusy) { actions.onHealthFix(listOf(item.fixId)) }
                            }
                            HealthButton(stringResource(R.string.notes_health_open), true) { actions.onOpenNote(item.note) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun HealthButton(label: String, enabled: Boolean, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
        Text(label, style = HqType.BodySmBold, color = if (enabled) Mts.BrandBlue else Mts.InkMuted)
    }
}

