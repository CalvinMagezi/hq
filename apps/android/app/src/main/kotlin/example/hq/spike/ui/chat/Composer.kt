package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.Haptic
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberHaptic
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.CursorAt
import example.hq.spike.ui.theme.rememberFieldText

private val FieldShape = RoundedCornerShape(24.dp)
private val ChipShape = RoundedCornerShape(12.dp)

/** The message box with Plus, Send and the chips above it. While HQ writes, Send turns into Stop in the same place. Enter adds a line; only the button sends. */
@Composable
fun Composer(state: ChatUiState, actions: ChatActions, onVoice: (Int, Int) -> Unit = { _, _ -> }) {
    // Something shaped like a key in the draft holds Send until the owner chooses what to do.
    val found = remember(state.draft) { SecretGuard.find(state.draft) }
    var sendAnywayFor by remember { mutableStateOf<String?>(null) }
    val guarded = found != null && sendAnywayFor != state.draft
    Column(
        Modifier.fillMaxWidth().background(Mts.Surface000).drawBehind { drawLine(Mts.Hairline, Offset.Zero, Offset(size.width, 0f), 1.dp.toPx()) }
            .padding(start = 8.dp, top = 8.dp, end = 8.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (state.files.isNotEmpty()) FileChips(state.files, actions)
        state.replyingTo?.let { id -> ReplyBar(state.findMessage(id), actions.onCancelReply) }
        if (guarded && found != null) SecretGuardBanner(state.draft, found, actions.onDraft) { sendAnywayFor = state.draft }
        if (state.offRecord) OffRecordLine()
        if (state.dictation.active) DictationLine(state.dictation)
        if (state.contexts.isNotEmpty() || state.editing != null) ItemChips(state, actions)
        // Words that may have been misheard, only while they are still in the box.
        val fixes = remember(state.draft, state.wordFixes) { state.wordFixes.filter { it.placeIn(state.draft) != null } }
        if (fixes.isNotEmpty() && !state.dictation.active) WordFixRow(fixes, actions.onAcceptFix, actions.onRejectFix, Modifier.padding(horizontal = 8.dp))
        if (state.canBeside && (state.draft.isNotBlank() || state.files.isNotEmpty())) BesideLine(state.beside, actions.onBeside)
        MessageRow(state, actions, onVoice, sendHeld = guarded)
    }
}

/** What is attached to the next message. HQ reads only what is shown here. */
@Composable
private fun ItemChips(state: ChatUiState, actions: ChatActions) {
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (state.editing != null) Chip(HqIcons.Edit, "Editing a message", "Stop editing", actions.onCancelEdit)
        state.contexts.forEach { item ->
            Chip(if (item.kind == ContextRef.Kind.Note) HqIcons.Notes else HqIcons.Tasks, item.label, "Remove ${item.label}") { actions.onRemoveContext(item) }
        }
    }
}

@Composable
private fun Chip(icon: ImageVector, label: String, removeLabel: String, onRemove: () -> Unit) {
    Row(
        Modifier.heightIn(min = 48.dp).widthIn(max = 280.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CircleShape).padding(start = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(16.dp), tint = Mts.Ink)
        Text(label, style = HqType.ToolLine, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = removeLabel, onClick = onRemove).semantics { contentDescription = removeLabel }, contentAlignment = Alignment.Center) {
            Icon(HqIcons.Close, null, Modifier.size(16.dp), tint = Mts.Ink)
        }
    }
}

/** The files waiting to go with the message: a name, the size or what went wrong, and an x. Retry shows only when trying again can work. */
@Composable
private fun FileChips(files: List<PendingFile>, actions: ChatActions) {
    if (files.any { it.error == FileError.TooBig }) {
        Text(stringResource(R.string.chat_remove_big), style = HqType.Caption, color = Mts.DangerText, modifier = Modifier.padding(horizontal = 16.dp))
    }
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        files.forEach { file ->
            val failed = file.status == FileStatus.Failed
            Row(
                Modifier.heightIn(min = 48.dp).widthIn(max = 240.dp).clip(ChipShape).background(Mts.Surface100).border(1.dp, if (failed) Mts.DangerText else Mts.Hairline, ChipShape)
                    .then(if (file.retryable) Modifier.clickable(role = Role.Button, onClickLabel = "Try uploading ${file.name} again") { actions.onRetryFile(file.id) } else Modifier)
                    .padding(start = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(32.dp).background(Mts.Surface200, RoundedCornerShape(6.dp)), contentAlignment = Alignment.Center) {
                    Icon(HqIcons.File, null, Modifier.size(18.dp), tint = Mts.Ink)
                }
                Column(Modifier.weight(1f, fill = false)) {
                    Text(file.name, style = HqType.ToolLine, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 140.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(fileLine(file), style = HqType.Caption, color = if (failed) Mts.DangerText else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        // Never squeezed: with no room it broke one letter to a line and pushed the box down.
                        if (file.retryable) Text(stringResource(R.string.chat_retry), style = HqType.NavLabel, color = Mts.Ink, maxLines = 1, softWrap = false)
                    }
                }
                Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = "Remove ${file.name}") { actions.onRemoveFile(file.id) }.semantics { contentDescription = "Remove ${file.name}" }, contentAlignment = Alignment.Center) {
                    Icon(HqIcons.Close, null, Modifier.size(20.dp), tint = Mts.Ink)
                }
            }
        }
    }
}

@Composable
private fun fileLine(file: PendingFile): String = when (file.status) {
    FileStatus.Uploading -> stringResource(R.string.chat_file_uploading)
    FileStatus.Failed -> stringResource(
        when (file.error) {
            FileError.TooBig -> R.string.chat_file_too_big
            FileError.Empty -> R.string.chat_file_empty
            else -> R.string.chat_file_failed
        },
    )
    FileStatus.Ready -> sizeWords(file.size)
}

private fun sizeWords(size: Long): String = when {
    size < 0 -> ""
    size < 1024 -> "$size B"
    size < 1024 * 1024 -> "${Math.round(size / 1024.0)} KB"
    else -> "%.1f MB".format(java.util.Locale.US, size / (1024.0 * 1024.0))
}

@Composable
private fun MessageRow(state: ChatUiState, actions: ChatActions, onVoice: (Int, Int) -> Unit, sendHeld: Boolean) {
    // Beside the buttons the box is a third of a phone's width with words in it. Once they need a second line it takes the whole width, over the
    // buttons, and keeps it until it is empty, so it does not jump back and forth while a line is written and taken back.
    var tall by rememberSaveable { mutableStateOf(false) }
    if (tall && state.draft.isEmpty()) tall = false
    ComposerRow(tall) {
        Box(Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = "Add to this chat", onClick = actions.onOpenAdd).semantics { contentDescription = "Add to this chat" }, contentAlignment = Alignment.Center) {
            Icon(HqIcons.Plus, null, Modifier.size(24.dp), tint = Mts.Ink)
        }
        val focus = remember { androidx.compose.ui.focus.FocusRequester() }
        val focusManager = androidx.compose.ui.platform.LocalFocusManager.current
        val keyboard = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
        // Each cue acts once. The box leaves the screen with the Vault tab or a topic page and comes back; counts left over from earlier must not
        // open the keyboard again, or close it on a person who just tapped the box.
        LaunchedEffect(state.focusDraft) {
            if (ComposerCues.focusDue(state.focusDraft, state.focusServed)) { actions.onFocusServed(); focus.requestFocus(); keyboard?.show() }
        }
        val sentWhenShown = remember { state.composerSent }
        LaunchedEffect(state.composerSent) {
            if (ComposerCues.sentSince(sentWhenShown, state.composerSent)) { focusManager.clearFocus(); keyboard?.hide() }
        }
        val listening = state.dictation.active
        val field = rememberFieldText(state.draft, CursorAt(state.dictation.rev, state.dictation.cursor), actions.onDraft)
        BasicTextField(
            value = field.value, onValueChange = field.onChange, readOnly = listening, textStyle = HqType.Body.copy(color = Mts.Ink),
            cursorBrush = SolidColor(Mts.Ink), maxLines = MAX_LINES, onTextLayout = { if (it.lineCount > 1) tall = true },
            // A box being written in may be dictated into next: have the speech model ready.
            modifier = Modifier.fillMaxWidth().onFocusChanged { if (it.isFocused) actions.onWantSpeech() }.focusRequester(focus).heightIn(min = 48.dp).clip(FieldShape).background(Mts.Surface100)
                .border(1.dp, Mts.Line, FieldShape).padding(horizontal = 16.dp, vertical = 11.dp),
            decorationBox = { inner ->
                Box {
                    if (state.draft.isEmpty()) Text(if (listening) stringResource(if (state.dictation.phase == DictationPhase.Listening) R.string.chat_voice_listening_hint else R.string.chat_voice_wait) else composerHint(state), style = HqType.Body, color = Mts.InkMuted, maxLines = 1)
                    inner()
                    // While the words are being written a tap on the box ends listening; the next tap puts the cursor where it is wanted.
                    if (listening) Box(Modifier.matchParentSize().clickable(role = Role.Button, onClickLabel = stringResource(R.string.chat_voice_stop), indication = null, interactionSource = remember { MutableInteractionSource() }, onClick = actions.onStopDictating))
                }
            },
            keyboardOptions = HqKeyboard.Sentences,
            visualTransformation = remember(state.wordFixes) { underlineFixes(state.wordFixes) },
        )
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
            // Off the record sits by the send button; an edit keeps the edited message's marks, so it is not offered then.
            if (state.editing == null) OffRecordToggle(state.offRecord, actions.onToggleOffRecord)
            val tick = rememberTick()
            // One tick when the microphone is really open: that is when to start talking.
            val haptic = rememberHaptic()
            var lastPhase by remember { mutableStateOf(state.dictation.phase) }
            LaunchedEffect(state.dictation.phase) {
                if (state.dictation.phase == DictationPhase.Listening && lastPhase != DictationPhase.Listening) haptic(Haptic.Tick)
                lastPhase = state.dictation.phase
            }
            // Three controls at rest: Plus, the field, and one button that is voice, send or stop. With words in the box the microphone stays beside
            // Send so the owner can add more where the cursor is. While the microphone listens, the button that ends it sits beside Send.
            val selection = field.value.selection
            if (listening) {
                val phase = state.dictation.phase
                if (phase == DictationPhase.Listening) DictationStopButton { tick(); actions.onStopDictating() }
                else DictationWaitButton(canStop = phase == DictationPhase.Starting) { tick(); actions.onStopDictating() }
                // While the model loads the box can still be empty with words waiting, so Send is open then too.
                val waiting = phase == DictationPhase.Listening && state.dictation.cold
                SendButton(phase != DictationPhase.Finishing && (state.canSend || waiting) && !sendHeld) { tick(); actions.onDictateSend() }
            } else when (ChatSlot.sendKey(state.running, state.draft, state.files.isNotEmpty() || state.editing != null, canQueue = state.editing == null, beside = state.beside)) {
                SendKey.Stop -> StopButton { tick(); actions.onStop() }
                SendKey.StopAndSend -> {
                    StopButton { tick(); actions.onStop() }
                    SendButton(state.canSend && !sendHeld, if (state.beside) stringResource(R.string.stream_start) else "Send") { tick(); actions.onSend() }
                }
                SendKey.Send -> {
                    VoiceButton { onVoice(selection.min, selection.max) }
                    SendButton(state.canSend && !sendHeld) { tick(); actions.onSend() }
                }
                SendKey.Voice -> VoiceButton { onVoice(selection.min, selection.max) }
            }
        }
    }
}

/**
 * Plus, the box and the buttons at the end: in one line, or, when [tall], the box over the full width with the buttons under it. The buttons are in
 * the same place either way, at the bottom corners, and the box stays the same node, so it keeps its cursor and the keyboard.
 */
@Composable
private fun ComposerRow(tall: Boolean, content: @Composable () -> Unit) {
    Layout(content, Modifier.fillMaxWidth()) { (plus, box, buttons), limits ->
        val gap = 4.dp.roundToPx()
        val loose = limits.copy(minWidth = 0, minHeight = 0)
        val start = plus.measure(loose)
        val end = buttons.measure(loose)
        val width = limits.maxWidth
        val beside = (width - start.width - end.width - gap * 2).coerceAtLeast(0)
        val inset = if (tall) TALL_INSET.roundToPx() else 0
        val room = if (tall) width - inset * 2 else beside
        val field = box.measure(loose.copy(minWidth = room, maxWidth = room))
        val row = maxOf(start.height, end.height)
        val height = if (tall) field.height + gap + row else maxOf(field.height, row)
        layout(width, height) {
            start.placeRelative(0, height - start.height)
            field.placeRelative(if (tall) inset else start.width + gap, if (tall) 0 else height - field.height)
            end.placeRelative(width - end.width, height - end.height)
        }
    }
}

private val TALL_INSET = 4.dp

@Composable
private fun SendButton(enabled: Boolean, label: String = "Send", onSend: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(CircleShape).background(if (enabled) Mts.BrandGreen else Mts.Surface200).alpha(if (enabled) 1f else 0.5f)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = label, onClick = onSend),
        contentAlignment = Alignment.Center,
    ) {
        Icon(HqIcons.Send, label, Modifier.size(24.dp), tint = if (enabled) Mts.OnGreen else Mts.InkMuted)
    }
}

@Composable
private fun VoiceButton(onVoice: () -> Unit) {
    val label = stringResource(R.string.chat_voice)
    // The microphone opens as the finger goes down, not when it lifts. A screen reader's click, which has no finger, still works.
    var pressed by remember { mutableStateOf(false) }
    val start by rememberUpdatedState(onVoice)
    Box(
        Modifier.size(48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Line, CircleShape)
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    pressed = true
                    start()
                    if (waitForUpOrCancellation() == null) pressed = false
                }
            }
            .clickable(role = Role.Button, onClickLabel = label) {
                if (!pressed) start()
                pressed = false
            }.semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(HqIcons.Mic, null, Modifier.size(24.dp), tint = Mts.Ink)
    }
}

/** Ends dictation. Ringed in green while the microphone is open, so it cannot be mistaken for HQ's Stop or for Send. */
@Composable
private fun DictationStopButton(onStop: () -> Unit) {
    val label = stringResource(R.string.chat_voice_stop)
    Box(
        Modifier.size(48.dp).clip(CircleShape).background(Mts.Surface200).border(2.dp, Mts.BrandGreen, CircleShape)
            .clickable(role = Role.Button, onClickLabel = label, onClick = onStop).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(16.dp).background(Mts.Ink, RoundedCornerShape(4.dp)))
    }
}

/** The wait before the microphone is open, or after Stop while the model finishes the words. A tap while it opens calls it off. */
@Composable
private fun DictationWaitButton(canStop: Boolean, onStop: () -> Unit) {
    val label = stringResource(if (canStop) R.string.chat_voice_stop else R.string.chat_voice_finishing)
    Box(
        Modifier.size(48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Line, CircleShape)
            .clickable(enabled = canStop, role = Role.Button, onClickLabel = label, onClick = onStop).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        CircularProgressIndicator(Modifier.size(20.dp), color = Mts.Ink, strokeWidth = 2.dp)
    }
}

/** One line above the box while the microphone is on, read out by TalkBack when it changes. */
@Composable
private fun DictationLine(dictation: DictationUi) {
    val text = stringResource(
        when {
            dictation.phase == DictationPhase.Starting -> R.string.chat_voice_starting
            dictation.phase == DictationPhase.Finishing -> R.string.chat_voice_finishing
            dictation.cold -> R.string.voice_cold_line
            else -> R.string.chat_voice_listening
        },
    )
    Text(text, style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp).semantics { liveRegion = LiveRegionMode.Polite })
}

@Composable
private fun StopButton(onStop: () -> Unit) {
    Box(
        Modifier.size(48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Line, CircleShape)
            .clickable(role = Role.Button, onClickLabel = "Stop", onClick = onStop).semantics { contentDescription = "Stop" },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(16.dp).background(Mts.Ink, RoundedCornerShape(4.dp)))
    }
}

private const val MAX_LINES = 6

/** What the empty box says: the topic it writes to, when a topic's page or chat is open, else HQ. */
@Composable
private fun composerHint(state: ChatUiState): String {
    if (state.job != null) return stringResource(R.string.stream_composer)
    val page = state.topics.page?.topic
    val chat = page?.takeIf { state.topics.hasChats } ?: state.topics.chat.takeIf { page == null }
    return when {
        chat != null -> stringResource(R.string.topic_chat_composer, chat.tag)
        page != null -> stringResource(R.string.topic_composer_label, page.name)
        else -> stringResource(R.string.chat_message_hq)
    }
}
