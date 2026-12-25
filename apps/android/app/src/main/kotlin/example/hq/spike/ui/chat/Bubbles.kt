package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.ToolStep
import example.hq.spike.ui.chat.blocks.AttachedFile
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.ReplyBody
import example.hq.spike.ui.chat.blocks.ReplyCards
import example.hq.spike.ui.chat.blocks.StepCards
import example.hq.spike.ui.chat.blocks.rememberTypedText
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val UserShape = RoundedCornerShape(topStart = 20.dp, topEnd = 6.dp, bottomEnd = 20.dp, bottomStart = 20.dp)
private val ReplyShape = RoundedCornerShape(topStart = 6.dp, topEnd = 20.dp, bottomEnd = 20.dp, bottomStart = 20.dp)
private const val USER_BUBBLE_SHARE = 0.84f

/**
 * Wraps its content but is never wider than [share] of the width on offer. It does what `BoxWithConstraints` plus `widthIn` did, without
 * the second composition pass inside the list that `BoxWithConstraints` costs for every question on the screen.
 */
private fun Modifier.maxWidthShare(share: Float): Modifier = layout { measurable, c ->
    val cap = if (c.hasBoundedWidth) minOf(c.maxWidth, (c.maxWidth * share).toInt()).coerceAtLeast(c.minWidth) else c.maxWidth
    val placeable = measurable.measure(c.copy(maxWidth = cap))
    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
}

@Composable
fun UserBubble(
    text: String,
    sending: Boolean,
    files: List<Attachment> = emptyList(),
    onOpenFile: (Attachment) -> Unit = {},
    modifier: Modifier = Modifier,
    spoken: Boolean = false,
    sendStatus: SendStatus? = null,
    onRetrySend: () -> Unit = {},
    /** Removes a message that waits on the phone. */
    onRemove: () -> Unit = {},
    /** Send now on a message HQ holds for its next step. */
    onSendNow: () -> Unit = {},
    /** HQ's reason when it would not take a waiting message. */
    refused: String? = null,
    /** Press and hold on a picture, which covers the bubble's own. */
    onHold: (() -> Unit)? = null,
) {
    Box(modifier.fillMaxWidth()) {
        Column(Modifier.align(Alignment.CenterEnd).maxWidthShare(USER_BUBBLE_SHARE).alpha(if (sending) 0.7f else 1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (text.isNotBlank()) {
                Text(rememberTypedText(text), style = HqType.Body, color = Mts.Ink, modifier = Modifier.align(Alignment.End).background(Mts.Surface200, UserShape).padding(horizontal = 16.dp, vertical = 12.dp))
            }
            if (spoken) {
                val byVoice = stringResource(R.string.chat_asked_by_voice)
                Text(stringResource(R.string.chat_spoken), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.align(Alignment.End).semantics { contentDescription = byVoice })
            }
            files.forEach { AttachedFile(it, { onOpenFile(it) }, Modifier.align(Alignment.End), onHold = onHold) }
            when (sendStatus) {
                SendStatus.Sending -> Text(stringResource(R.string.chat_sending), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.align(Alignment.End))
                SendStatus.SteerWaiting -> Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.chat_steer_waiting), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.weight(1f, fill = false))
                    BubbleAction(stringResource(R.string.chat_steer_send_now), onSendNow)
                }
                SendStatus.SteerUsed -> Text(stringResource(R.string.chat_steer_used), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.align(Alignment.End))
                SendStatus.NotSent -> Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.chat_not_sent), style = HqType.Caption, color = Mts.DangerText)
                    BubbleAction(stringResource(R.string.chat_try_again), onRetrySend)
                }
                SendStatus.WaitOffline, SendStatus.WaitReply, SendStatus.WaitNext -> Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    val line = when (sendStatus) {
                        SendStatus.WaitOffline -> R.string.chat_wait_offline
                        SendStatus.WaitReply -> R.string.chat_wait_reply
                        else -> R.string.chat_wait_next
                    }
                    Text(stringResource(line), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.weight(1f, fill = false))
                    BubbleAction(stringResource(R.string.outbox_remove), onRemove)
                }
                SendStatus.Refused, SendStatus.Waited -> Column(Modifier.align(Alignment.End), horizontalAlignment = Alignment.End) {
                    if (sendStatus == SendStatus.Waited) Text(stringResource(R.string.fail_send_message_waited), style = HqType.Caption, color = Mts.DangerText)
                    else {
                        Text(stringResource(R.string.chat_not_sent), style = HqType.Caption, color = Mts.DangerText)
                        refused?.takeIf { it.isNotBlank() }?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        BubbleAction(stringResource(if (sendStatus == SendStatus.Waited) R.string.outbox_send_now else R.string.chat_try_again), onRetrySend)
                        BubbleAction(stringResource(R.string.outbox_remove), onRemove)
                    }
                }
                null -> {}
            }
        }
    }
}

/** A small green word under a bubble (Try again, Remove), with a touch target of at least 48 dp in height. */
@Composable
private fun BubbleAction(label: String, onClick: () -> Unit) {
    Text(
        label,
        style = HqType.BodySmBold,
        color = Mts.BrandGreen,
        modifier = Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 8.dp, vertical = 12.dp).wrapContentHeight(Alignment.CenterVertically),
    )
}

@Composable
private fun ReplyFrame(modifier: Modifier = Modifier, border: androidx.compose.ui.graphics.Color = Mts.Hairline, content: @Composable () -> Unit) {
    Column(
        modifier.fillMaxWidth().clip(ReplyShape).background(Mts.Surface100).border(1.dp, border, ReplyShape)
            .padding(horizontal = 16.dp, vertical = 12.dp),
        content = { content() },
    )
}

@Composable
fun ReplyBubble(
    message: UiMessage, blocks: BlockActions, lifted: Boolean = false, modifier: Modifier = Modifier, onUsed: ((String) -> Unit)? = null,
    /** A question card's buttons, or the answer given; null for a message that offers none. */
    quick: QuickReplies.State? = null, onQuickReply: (String, String) -> Unit = { _, _ -> }, onQuickOther: (String) -> Unit = {},
    showReviewedButton: Boolean = false, threadId: String? = null, through: String? = null, onMarkReviewed: (suspend (String, String) -> Unit)? = null, onRefreshThread: () -> Unit = {},
) = ReplyFrame(modifier, if (lifted) Mts.Line else Mts.Hairline) {
    if (message.text.isNotBlank()) ReplyBody(message.text, blocks)
    val cards = remember(message.tools) { StepCards.of(message.tools) }
    message.files.forEach { f -> AttachedFile(f, { blocks.onOpenFile(f) }, Modifier.padding(top = 12.dp), onExport = { format -> blocks.onExportFile(f, format) }) }
    ReplyCards(cards, message.createdAt.let { if (it.isBlank()) "just now" else ChatTime.since(it) }, blocks, Modifier.padding(top = 12.dp))
    // A notice is an owner-facing line, not an answer: it carries no footer.
    if (message.tools.isNotEmpty() && message.work.notice == null) QuietFooter(message.tools, if (onUsed != null && !lifted) ({ onUsed(message.id) }) else null)
    AdviceChips(message.advice, Modifier.padding(top = 12.dp))
    blocks.onOpenTopic?.let { open -> if (message.work.fromTopics.isNotEmpty()) FromTopicChips(message.work.fromTopics, open) }
    // Only a saved reply knows its turn: the line asks HQ what Undo would do, so an old reply shows what is true now.
    // The copy lifted over the message sheet is for reading and copying: it draws none of the lines below that act (Undo, Forget, answer buttons, cards), which the real reply under it keeps.
    message.work.changedNotes?.let { if (!lifted && !message.id.startsWith("local-")) ChangedNotesLine(it) }
    // What HQ saved on its own while answering: one quiet line each, with Forget. Only a saved reply knows its turn.
    message.work.turn?.let { if (!lifted && !message.id.startsWith("local-")) SavedMemoriesLine(it, message.createdAt) }
    if (!lifted && !message.id.startsWith("local-")) blocks.onTopicChat?.let { open ->
        message.work.topicCards.forEachIndexed { i, card -> if (card != null) TopicCardHost(message.id, i, card, blocks.topicNow, open) }
        message.work.reportsOn?.let { TopicOpenButton(it, open, Modifier.padding(top = 8.dp)) }
    }
    if (quick != null && !lifted) QuickReplyRow(quick, { text -> onQuickReply(message.id, text) }, { onQuickOther(message.id) })
    // A settings card is HQ's own drawing of a setting, never text from the reply: only a saved reply names one.
    if (!lifted && !message.id.startsWith("local-")) message.settingsCards.forEach { id -> SettingsCardHost(id, blocks.onOpenLink, Modifier.padding(top = 12.dp)) }
    if (!lifted && showReviewedButton && !message.taint.isNullOrBlank() && threadId != null && !through.isNullOrBlank() && onMarkReviewed != null) {
        example.hq.spike.ui.inbox.ReviewedSafeButton(threadId, through, onMarkReviewed, Modifier.padding(top = 8.dp), onRefreshThread = onRefreshThread)
    }
}

/**
 * The one quiet line under a finished reply ("3 steps · sources"). The steps part opens the steps in plain words and the sources part
 * opens the sheet of what HQ used; each is its own 44 dp target. Replaces the two separate footers the design retired (board T-Rules).
 */
@Composable
private fun QuietFooter(tools: List<ToolStep>, onUsed: (() -> Unit)?) {
    var open by remember { mutableStateOf(false) }
    val lines = remember(tools) { ToolWords.lines(tools) }
    val steps = androidx.compose.ui.res.pluralStringResource(R.plurals.chat_quiet_steps, lines.size, lines.size)
    val expanded = stringResource(if (open) R.string.inbox_update_expanded else R.string.inbox_update_collapsed)
    Column(Modifier.padding(top = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.defaultMinSize(minWidth = 44.dp, minHeight = 44.dp).clickable(role = Role.Button) { open = !open }.semantics { stateDescription = expanded },
                contentAlignment = Alignment.CenterStart,
            ) { Text(steps, style = HqType.ToolLine, color = Mts.InkMuted) }
            if (onUsed != null) {
                Text("\u00B7", style = HqType.ToolLine, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 6.dp))
                Box(Modifier.defaultMinSize(minWidth = 44.dp, minHeight = 44.dp).clickable(role = Role.Button, onClick = onUsed), contentAlignment = Alignment.CenterStart) {
                    Text(stringResource(R.string.chat_quiet_sources), style = HqType.ToolLine, color = Mts.BrandBlue)
                }
            }
        }
        if (open) lines.forEach { Step(it.text(), done = true) }
    }
}

/** A step's sentence, with the note, page or search it named. */
@Composable
private fun StepLine.text(): String = stringResource(res, *args.toTypedArray())

@Composable
private fun Step(label: String, done: Boolean) {
    Row(Modifier.heightIn(min = 32.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        if (done) Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.BrandGreen) else Spinner(16)
        Text(label, style = HqType.BodySm, color = Mts.InkMuted)
    }
}

@Composable
fun Spinner(size: Int, color: androidx.compose.ui.graphics.Color = Mts.BrandBlue) {
    CircularProgressIndicator(Modifier.size(size.dp), color = color, strokeWidth = 2.dp)
}

/**
 * The reply being written. One live line says what HQ is doing now and is replaced by the next step, never stacked (the web does
 * the same). The steps done so far wait behind a tap on that line; the answer's words arrive below it. The line is one row high
 * whatever it says, so the answer does not jump as steps change.
 */
@Composable
fun LiveReplyBubble(live: LiveReply, blocks: BlockActions) = ReplyFrame {
    var open by remember { mutableStateOf(false) }
    val running = live.steps.lastOrNull { !it.done }?.line
    val line = running?.let { LiveWords.present(it) ?: it }
    val done = live.steps.count { it.done }
    val idle = LiveWords.idle(live.text.isNotBlank(), done)
    val headline = when {
        line != null -> line.text()
        idle == R.string.chat_live_next_step -> stringResource(idle, done)
        else -> stringResource(idle)
    }
    val hasSteps = live.steps.isNotEmpty()
    val expandedWords = stringResource(if (open) R.string.inbox_update_expanded else R.string.inbox_update_collapsed)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 40.dp)
            .then(if (hasSteps) Modifier.clickable(role = Role.Button) { open = !open }.semantics { stateDescription = expandedWords } else Modifier),
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Spinner(18)
        Text(
            headline, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
        )
        if (hasSteps) {
            Text(androidx.compose.ui.res.pluralStringResource(R.plurals.chat_steps, live.steps.size, live.steps.size), style = HqType.ToolLine, color = Mts.InkMuted, maxLines = 1)
            Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp).rotate(if (open) 180f else 0f), tint = Mts.InkMuted)
        }
    }
    if (open && hasSteps) {
        // A long run scrolls inside its own box, so opening the list never pushes the answer off the screen.
        Column(
            Modifier.padding(top = 4.dp).heightIn(max = 220.dp).verticalScroll(rememberScrollState())
                .drawBehind { drawRect(Mts.Hairline, size = Size(2.dp.toPx(), size.height)) }.padding(start = 6.dp),
        ) { live.steps.forEach { Step(it.line.text(), it.done) } }
    }
    if (live.text.isNotBlank()) ReplyBody(live.text, blocks, Modifier.padding(top = 8.dp), streaming = true)
    AdviceRunningLine(live.advising, Modifier.padding(top = 8.dp))
    AdviceChips(live.advice, Modifier.padding(top = 8.dp))
}

@Composable
fun FailedCard(onRetry: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)
            .border(1.dp, Mts.Hairline, RoundedCornerShape(12.dp)).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Warning, null, Modifier.size(20.dp), tint = Mts.Amber)
            Text(stringResource(R.string.chat_hq_did_not_finish), style = HqType.BodySm, color = Mts.Ink)
        }
        Row(
            Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).clickable(role = Role.Button, onClick = onRetry)
                .padding(horizontal = 24.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(HqIcons.RotateCw, null, Modifier.size(18.dp), tint = Mts.Ink)
            Text(stringResource(R.string.chat_retry), style = HqType.BodySmBold, color = Mts.Ink)
        }
    }
}
