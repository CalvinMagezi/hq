package example.hq.spike.ui.chat

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlin.math.roundToInt
import kotlinx.coroutines.launch

/** How far a message follows the finger to the right before letting go starts a reply. */
internal object SwipeReply {
    const val TRIGGER_DP = 64f
    const val MAX_DP = 96f
    private const val PAST_TRIGGER = 0.4f

    /** The bubble moves right only, slower once past the trigger, and never past [max]. */
    fun follow(offset: Float, dx: Float, trigger: Float, max: Float): Float {
        val step = if (offset >= trigger && dx > 0) dx * PAST_TRIGGER else dx
        return (offset + step).coerceIn(0f, max)
    }

    fun fires(offset: Float, trigger: Float): Boolean = offset >= trigger
}

/** The words of a quote line: one line of the answered message, or a stand-in when it is not loaded. */
internal object QuoteWords {
    private const val MAX = 80

    /** How much of a long message is looked at, so its marks can go and enough words are still left. */
    private const val LOOK = 5

    /** The first words as they read on the screen: one line, without the marks that make bold or a heading. */
    fun snippet(text: String, max: Int = MAX): String {
        val one = Plain.preview(text.take(max * LOOK))
        return if (one.length > max) one.take(max - 1).trimEnd() + "…" else one
    }
}

/**
 * Swipe a message right to answer it. Plain pointer input and one offset, nothing that runs while the list scrolls,
 * so it costs nothing on a low-end phone. Long-press Reply does the same for anyone who cannot swipe.
 */
@Composable
fun Modifier.swipeToReply(enabled: Boolean, onReply: () -> Unit): Modifier {
    if (!enabled) return this
    val density = LocalDensity.current
    val trigger = with(density) { SwipeReply.TRIGGER_DP.dp.toPx() }
    val max = with(density) { SwipeReply.MAX_DP.dp.toPx() }
    val offset = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val reply by rememberUpdatedState(onReply)
    return this
        .pointerInput(Unit) {
            detectHorizontalDragGestures(
                onDragEnd = {
                    if (SwipeReply.fires(offset.value, trigger)) reply()
                    scope.launch { offset.animateTo(0f) }
                },
                onDragCancel = { scope.launch { offset.animateTo(0f) } },
            ) { change, dx ->
                val before = offset.value
                val next = SwipeReply.follow(before, dx, trigger, max)
                if (next != before) change.consume()
                if (!SwipeReply.fires(before, trigger) && SwipeReply.fires(next, trigger)) haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                scope.launch { offset.snapTo(next) }
            }
        }
        .offset { IntOffset(offset.value.roundToInt(), 0) }
}

/** The line above a message: what it answers, and whether it is off the record or starred. Drawn only when there is something to say. */
@Composable
fun MarkLine(m: UiMessage, quoted: UiMessage?, modifier: Modifier = Modifier) {
    if (m.replyTo == null && !m.offRecord && !m.starred) return
    val alignEnd = m.speaker == Speaker.User
    Row(
        modifier.fillMaxWidth().padding(bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, if (alignEnd) Alignment.End else Alignment.Start),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (m.replyTo != null) QuoteLine(quoted, Modifier.weight(1f, fill = false))
        if (m.offRecord) {
            Icon(HqIcons.EyeOff, null, Modifier.size(14.dp), tint = Mts.InkMuted)
            Text(stringResource(R.string.chat_off_record_label), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
        }
        if (m.starred) Icon(HqIcons.Star, stringResource(R.string.shelf_saved), Modifier.size(14.dp), tint = Mts.Amber)
    }
}

@Composable
private fun QuoteLine(quoted: UiMessage?, modifier: Modifier = Modifier) {
    val words = if (quoted == null) stringResource(R.string.chat_quote_missing) else QuoteWords.snippet(quoted.text)
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.Reply, null, Modifier.size(14.dp), tint = Mts.InkMuted)
        Text(words, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Above the field while the next send answers a message: who and what, and an x to stop. */
@Composable
fun ReplyBar(quoted: UiMessage?, onCancel: () -> Unit) {
    val who = stringResource(if (quoted?.speaker == Speaker.Reply) R.string.chat_reply_hq else R.string.chat_reply_you)
    val cancel = stringResource(R.string.chat_reply_cancel)
    Row(
        Modifier.padding(horizontal = 8.dp).fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)
            .border(1.dp, Mts.Hairline, RoundedCornerShape(12.dp)).padding(start = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Reply, null, Modifier.size(16.dp), tint = Mts.Ink)
        androidx.compose.foundation.layout.Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.chat_replying_to, who), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
            Text(quoted?.let { QuoteWords.snippet(it.text) } ?: stringResource(R.string.chat_quote_missing), style = HqType.ToolLine, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = cancel, onClick = onCancel).semantics { contentDescription = cancel }, contentAlignment = Alignment.Center) {
            Icon(HqIcons.Close, null, Modifier.size(18.dp), tint = Mts.Ink)
        }
    }
}

/** The off-the-record switch beside the field. On, it is outlined in amber and the field says so. */
@Composable
fun OffRecordToggle(on: Boolean, onToggle: () -> Unit) {
    val label = stringResource(if (on) R.string.chat_off_record_on else R.string.chat_off_record_off)
    Box(
        Modifier.size(48.dp).clip(CircleShape).then(if (on) Modifier.background(Mts.Surface200).border(1.dp, Mts.Amber, CircleShape) else Modifier)
            .clickable(role = Role.Switch, onClickLabel = label, onClick = onToggle).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Icon(HqIcons.EyeOff, null, Modifier.size(22.dp).alpha(if (on) 1f else 0.6f), tint = if (on) Mts.Amber else Mts.Ink)
    }
}

/** One line above the field while off the record is on, so the owner never sends that way by accident. */
@Composable
fun OffRecordLine() {
    Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.EyeOff, null, Modifier.size(14.dp), tint = Mts.Amber)
        Text(stringResource(R.string.chat_off_record_on), style = HqType.Caption, color = Mts.Amber)
    }
}
