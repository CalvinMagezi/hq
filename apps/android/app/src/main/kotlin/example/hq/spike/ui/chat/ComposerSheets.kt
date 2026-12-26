package example.hq.spike.ui.chat

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.chat.blocks.rememberCopier
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.sheetTop
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

private val SheetShape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
private val PickerTop = 152.dp
/** What the message sheet leaves above its rows for the message itself. */
private val LiftedRoom = 220.dp
private val SmallText = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/**
 * The frame of a sheet from the foot of the screen. With [top] it reaches up to there; without, it is as tall as its content.
 * [scrolls] is for content with no list of its own: it scrolls when the screen is shorter than it, sideways or with large text.
 */
@Composable
internal fun SheetFrame(onClose: () -> Unit, top: androidx.compose.ui.unit.Dp?, scrolls: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    // Back, the scrim, a drag down and a flick all slide the sheet away first; onClose runs when it is gone.
    val drag = rememberSheetDrag(onClose)
    SheetBackHandler(drag)
    Box(Modifier.fillMaxSize()) {
        SheetScrim(drag)
        Column(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().then(if (top != null) Modifier.padding(top = sheetTop(top)).fillMaxHeight() else Modifier.padding(top = 24.dp))
                .sheetDrag(drag).clip(SheetShape).background(Mts.Surface100).imePadding().navigationBarsPadding(),
        ) {
            Box(Modifier.padding(top = 12.dp, bottom = 12.dp).size(width = 32.dp, height = 4.dp).align(Alignment.CenterHorizontally).background(Mts.Line, RoundedCornerShape(2.dp)))
            if (scrolls) Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), content = content) else content()
        }
    }
}

/** The system pickers. Registered where the screen stays composed: a launcher registered inside the sheet is unregistered when the sheet closes, before the picker returns. */
class SystemPickers(val photos: () -> Unit, val files: () -> Unit, val camera: () -> Unit = {})

@Composable
fun rememberSystemPickers(onFiles: (List<android.net.Uri>) -> Unit, onNotice: (String) -> Unit = {}): SystemPickers {
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { onFiles(it) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { onFiles(it) }
    val camera = rememberChatCamera({ onFiles(listOf(it)) }, onNotice)
    return remember(photos, files, camera) {
        SystemPickers(
            photos = { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
            files = { files.launch(arrayOf("*/*")) },
            camera = camera,
        )
    }
}

/** "Add to this chat": a note or a task from a picker, a photo or a file from the system's own pickers. */
@Composable
fun AddSheet(actions: ChatActions, pickers: SystemPickers) {
    SheetFrame(actions.onCloseAdd, top = null, scrolls = true) {
        Column(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 28.dp)) {
            Text(stringResource(R.string.chat_add_to_this_chat), style = HqType.H2, color = Mts.Ink)
            Text(stringResource(R.string.chat_hq_reads_what_you), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(top = 4.dp, bottom = 14.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Tile(HqIcons.Notes, "A note", Modifier.weight(1f)) { actions.onPickKind(ContextRef.Kind.Note) }
                Tile(HqIcons.Tasks, "A task", Modifier.weight(1f)) { actions.onPickKind(ContextRef.Kind.Task) }
            }
            Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                // The camera icon opens the camera; the gallery has its own tile.
                Tile(HqIcons.Camera, "Camera", Modifier.weight(1f)) { actions.onCloseAdd(); actions.onPicking(); pickers.camera() }
                Tile(HqIcons.Image, "A photo", Modifier.weight(1f)) { actions.onCloseAdd(); actions.onPicking(); pickers.photos() }
                Tile(HqIcons.File, "A file", Modifier.weight(1f)) { actions.onCloseAdd(); actions.onPicking(); pickers.files() }
            }
        }
    }
}

@Composable
private fun Tile(icon: ImageVector, label: String, modifier: Modifier, onClick: () -> Unit) {
    Column(
        modifier.heightIn(min = 96.dp).clip(RoundedCornerShape(16.dp)).background(Mts.Surface200).clickable(role = Role.Button, onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
    ) {
        Icon(icon, null, Modifier.size(28.dp), tint = Mts.Ink)
        Text(label, style = HqType.BodySmBold, color = Mts.Ink)
    }
}

/** Search a note or a task and tap one to attach it to the next message. */
@Composable
fun PickerSheet(picker: Picker, actions: ChatActions) {
    val isNote = picker.kind == ContextRef.Kind.Note
    SheetFrame(actions.onClosePicker, top = PickerTop) {
        Text(if (isNote) "Pick a note" else "Pick a task", style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        val shape = RoundedCornerShape(24.dp)
        // Notes list nothing until a few words are typed, so that box is ready for typing. Tasks list at once, and the keyboard would cover them.
        val focus = remember { androidx.compose.ui.focus.FocusRequester() }
        if (isNote) LaunchedEffect(Unit) { focus.requestFocus() }
        BasicTextField(
            value = picker.query, onValueChange = actions.onPickerQuery, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            modifier = Modifier.focusRequester(focus).padding(start = 16.dp, end = 16.dp, bottom = 4.dp).fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 11.dp),
            decorationBox = { inner -> Box { if (picker.query.isEmpty()) Text(if (isNote) "Search your notes" else "Search your tasks", style = HqType.Body, color = Mts.InkMuted); inner() } },
            keyboardOptions = HqKeyboard.Search,
            keyboardActions = HqKeyboard.searchActions(),
        )
        val hint = when {
            picker.results.isNotEmpty() -> null
            picker.loading -> "Looking…"
            picker.failed -> stringResource(R.string.chat_picker_failed)
            isNote && picker.query.isBlank() -> "Type a few words to find a note."
            else -> "Nothing matches that."
        }
        if (hint != null) Text(hint, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 16.dp))
        LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
            items(picker.results, key = { it.ref }) { PickRow(it) { actions.onChoose(it) } }
        }
    }
}

@Composable
private fun PickRow(item: ContextRef, onClick: () -> Unit) {
    Row(
        Modifier.padding(horizontal = 8.dp).fillMaxWidth().heightIn(min = 64.dp).clip(RoundedCornerShape(16.dp)).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(40.dp).background(Mts.Surface200, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
            Icon(if (item.kind == ContextRef.Kind.Note) HqIcons.Notes else HqIcons.Tasks, null, Modifier.size(22.dp), tint = Mts.Ink)
        }
        Column(Modifier.weight(1f)) {
            Text(item.label, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val sub = if (item.kind == ContextRef.Kind.Note) NoteRefs.folderTrail(item.ref) else item.ref
            if (sub.isNotBlank()) Text(sub, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Long press on a message: the message lifted above the dimmed screen, and what can be done with it. */
@Composable
fun MessageActionsSheet(state: ChatUiState, message: UiMessage, blocks: BlockActions, actions: ChatActions) {
    val drag = rememberSheetDrag(actions.onCloseSheet)
    SheetBackHandler(drag)
    val copy = rememberCopier()
    val isReply = message.speaker == Speaker.Reply
    val time = ChatTime.clock(message.createdAt)
    val header = stringResource(R.string.chat_msg_sheet_title) + if (time.isNotEmpty()) " · $time" else ""
    // Inside a topic page edit and regenerate are off: the server refuses them for a message that belongs to a topic.
    val inTopic = state.topics.page != null
    val canRegenerate = MessageSheetRules.canRegenerate(message, state.messages.lastOrNull(), state.running, inTopic)
    // Reply and star need the server's id, which a message still on its way does not have yet.
    val saved = MessageSheetRules.saved(message)
    val canEdit = MessageSheetRules.canEdit(message, state.running, inTopic)
    BoxWithConstraints(Modifier.fillMaxSize()) {
        SheetScrim(drag)
        // The message being acted on keeps its room above the rows, however many there are: on a short screen the rows scroll.
        val rowsAtMost = (maxHeight - LiftedRoom).coerceAtLeast(maxHeight / 2)
        Column(Modifier.fillMaxSize()) {
            Box(Modifier.weight(1f).fillMaxWidth().statusBarsPadding().padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 12.dp), contentAlignment = Alignment.BottomStart) {
                // It sits right above the sheet, and a long one scrolls in the room there is.
                Box(Modifier.verticalScroll(rememberScrollState())) {
                    val lift = Modifier.shadow(24.dp, RoundedCornerShape(20.dp), ambientColor = Color.Black, spotColor = Color.Black)
                    if (isReply) ReplyBubble(message, blocks, lifted = true, modifier = lift) else UserBubble(message.text, false, message.files, modifier = lift)
                }
            }
            Column(Modifier.fillMaxWidth().heightIn(max = rowsAtMost).sheetDrag(drag).clip(SheetShape).background(Mts.Surface100).navigationBarsPadding()) {
                Box(Modifier.padding(top = 12.dp, bottom = 12.dp).size(width = 32.dp, height = 4.dp).align(Alignment.CenterHorizontally).background(Mts.Line, RoundedCornerShape(2.dp)))
                Text(header.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 8.dp))
                Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
                    // The board's six rows first, in its order; the rest of what a message can do follows.
                    if (saved && !message.elsewhere) ActionRow(HqIcons.Reply, stringResource(R.string.chat_reply), null, { actions.onReply(message.id) })
                    if (saved) ActionRow(HqIcons.Star, stringResource(if (message.starred) R.string.chat_unstar else R.string.chat_star), null, { actions.onStar(message.id) }, tint = if (message.starred) Mts.Amber else Mts.Ink)
                    ActionRow(HqIcons.Copy, "Copy text", null, { copy(message.text); actions.onCloseSheet(); actions.onNotice("Copied") })
                    if (saved) ActionRow(HqIcons.Notes, stringResource(R.string.chat_save_vault), null, { actions.onSaveToVault(message.id) })
                    if (saved) ActionRow(HqIcons.Tasks, stringResource(R.string.chat_make_task), null, { actions.onMakeTask(message.id) })
                    // Fold by hand: only from the main chat, and never a message off the record (the server never groups those).
                    if (saved && state.topics.on && !inTopic && !message.offRecord && !message.elsewhere) ActionRow(HqIcons.Topic, stringResource(R.string.topic_fold_action), null, { actions.topicEdits.onStartFold(message.id) })
                    if (saved && isReply) ActionRow(HqIcons.Spark, stringResource(R.string.chat_what_used), null, { actions.onUsed(message.id) })
                    ActionRow(HqIcons.TextCursor, "Select text", null, { actions.onSelectText(message.text) })
                    if (canRegenerate) ActionRow(HqIcons.RotateCw, "Regenerate reply", "Runs the last question again. This reply is replaced.", { actions.onRegenerate(message.id) })
                    if (canEdit) ActionRow(HqIcons.Edit, "Edit and resend", "Puts the question back in the box. Sending it replaces what came after.", { actions.onEditResend(message.id) })
                }
            }
        }
    }
}

@Composable
internal fun ActionRow(icon: ImageVector, label: String, subtitle: String?, onClick: () -> Unit, tint: Color = Mts.Ink, minHeight: androidx.compose.ui.unit.Dp? = null) {
    Row(
        Modifier.padding(horizontal = 8.dp).fillMaxWidth().heightIn(min = minHeight ?: if (subtitle == null) 56.dp else 64.dp).clip(RoundedCornerShape(16.dp)).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(24.dp), tint = tint)
        Column(Modifier.weight(1f)) {
            Text(label, style = HqType.BodyBold, color = tint)
            if (subtitle != null) Text(subtitle, style = HqType.BodySm, color = Mts.InkMuted)
        }
    }
}
