package example.hq.spike.ui.helpers

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import example.hq.spike.R
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.asHeading

/** "14 min", "3 h" or "2 d" for a span in seconds, in the catalogue's words. */
internal fun spanWords(w: Words, seconds: Long): String {
    val mins = maxOf(1L, Math.round(seconds / 60.0))
    if (mins < 60) return w.s(R.string.helpers_span_min, mins)
    val hours = Math.round(mins / 60.0)
    return if (hours < 48) w.s(R.string.helpers_span_hour, hours) else w.s(R.string.helpers_span_day, Math.round(hours / 24.0))
}

/** The sentences of one lane, from its facts. */
internal fun laneHead(w: Words, l: LaneLine): String {
    if (l.leftPercent == null || l.window == null) return w.s(R.string.lanes_unread)
    val left = w.s(R.string.lanes_left, "${l.leftPercent}%", l.window)
    return l.resetsInSeconds?.let { "$left · ${w.s(R.string.lanes_resets, spanWords(w, it))}" } ?: left
}

internal fun laneNote(w: Words, l: LaneLine): String? =
    listOfNotNull(
        l.headingForPercent?.let { w.s(R.string.lanes_pace, "$it%") },
        l.oldSeconds?.let { w.s(R.string.lanes_old, spanWords(w, it)) },
        l.reason?.takeIf { l.leftPercent == null },
    ).joinToString(" · ").ifBlank { null }

internal fun laneLoad(w: Words, l: LaneLine): String =
    listOfNotNull(
        l.needs.takeIf { it > 0 }?.let { w.n(R.plurals.lanes_needs, it, it) },
        l.running.takeIf { it > 0 }?.let { w.n(R.plurals.lanes_running, it, it) },
    ).joinToString(" · ").ifBlank { w.s(R.string.lanes_idle) }

/**
 * Allowance and load per coding agent, with the one thing to do next. It sits above the helper cards on All, so a person
 * running several agents sees which lane has room before starting another job. An unreadable allowance says so and why.
 */
@Composable
internal fun LanesBlock(board: LaneBoard, picked: String?, onPick: (String?) -> Unit, modifier: Modifier = Modifier) {
    val w = rememberWords()
    // With no reading at all, one line under the box says so once; a row says it only beside others that could be read.
    val noneRead = board.noneRead
    Column(modifier.fillMaxWidth().testTag("lanes"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(w.s(R.string.lanes_title).uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.asHeading())
        Column(Modifier.fillMaxWidth().border(1.dp, Mts.Hairline, RoundedCornerShape(12.dp)).padding(horizontal = 12.dp)) {
            board.lines.forEachIndexed { i, l -> LaneRowView(w, l, divider = i > 0, picked = picked == l.lane, sayUnread = !noneRead) { onPick(if (picked == l.lane) null else l.lane) } }
        }
        if (noneRead) Text(w.s(R.string.lanes_none_read), style = HqType.Caption, color = Mts.InkMuted)
        if (board.quiet.isNotEmpty()) {
            Text(w.s(R.string.lanes_quiet, board.quiet.joinToString(", ") { HelperWords.agentName(w, it) }), style = HqType.Caption, color = Mts.InkMuted)
        }
        when (val next = board.next) {
            // The chip above counts them and their cards come next, so saying it again here would only push them down.
            is LaneNext.Needs, null -> {}
            is LaneNext.Low -> Text(w.s(R.string.lanes_next_low, next.lanes.joinToString(", ") { HelperWords.agentName(w, it) }), style = HqType.BodySm, color = Mts.Amber)
            LaneNext.Clear -> Text(w.s(R.string.lanes_next_clear), style = HqType.BodySm, color = Mts.InkMuted)
        }
    }
}

@Composable
private fun LaneRowView(w: Words, l: LaneLine, divider: Boolean, picked: Boolean, sayUnread: Boolean, onPick: () -> Unit) {
    val tone: Color = when (l.tone) {
        LaneTone.Danger -> Mts.DangerText
        LaneTone.Warn -> Mts.Amber
        LaneTone.Ok -> Mts.Ink
        LaneTone.Unknown -> Mts.InkMuted
    }
    if (divider) Box(Modifier.fillMaxWidth().height(1.dp).background(Mts.Hairline))
    Column(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(selected = picked, role = Role.Button, onClick = onPick).then(if (picked) Modifier.background(Mts.Surface200) else Modifier).padding(vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(HelperWords.agentName(w, l.lane), style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.weight(1f).alignByBaseline())
            Text(laneLoad(w, l), style = HqType.Caption, color = if (l.needs > 0) Mts.Amber else Mts.InkMuted, modifier = Modifier.alignByBaseline())
        }
        if (sayUnread || l.leftPercent != null) Text(laneHead(w, l), style = HqType.BodySm, color = tone)
        laneNote(w, l)?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
    }
}

/** Shown while the list is narrowed to one lane, so a short list is never mistaken for the whole fleet. */
@Composable
internal fun LanePickedLine(lane: String, onClear: () -> Unit, modifier: Modifier = Modifier) {
    val w = rememberWords()
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(w.s(R.string.lanes_only, HelperWords.agentName(w, lane)), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
        OutlineButton(w.s(R.string.lanes_show_all), onClick = onClear)
    }
}
