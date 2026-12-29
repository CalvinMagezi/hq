package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.TopicItem
import example.hq.spike.data.TopicRef
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant
import java.time.ZoneId

private val CardShape = RoundedCornerShape(12.dp)

/** Opens a topic; the message is where its page starts (a card's first message), or null for the top. */
typealias OpenTopic = (TopicRef, String?) -> Unit

/** One topic item of the list by its kind. A message is not drawn here: it is a bubble. */
@Composable
fun TopicRowView(item: TopicItem, lit: Boolean, onOpen: OpenTopic, onOpenGroup: (String) -> Unit, onFix: (TopicRef) -> Unit = {}) {
    when (item) {
        is TopicItem.Card -> TopicCardView(item, lit, onOpen, onFix = onFix)
        is TopicItem.Marker -> TopicMarkerView(item, onOpen)
        is TopicItem.TagHeader -> TagHeaderView(item, onOpen)
        is TopicItem.Group -> TopicGroupView(item, onOpenGroup)
        is TopicItem.Msg -> {}
    }
}

@Composable
private fun messagesWords(count: Int): String = pluralStringResource(R.plurals.topic_messages, count, count)

/** "13:05 to 14:10 · 52 messages", or "Until 14:10 · 52 messages" when the stretch's start is not known. */
@Composable
private fun stretchWords(first: String, last: String, count: Int): String {
    val n = messagesWords(count)
    if (last.isBlank()) return n
    val to = ChatTime.clock(last)
    return if (first.isNotBlank()) stringResource(R.string.topic_stretch_range, ChatTime.clock(first), to, n) else stringResource(R.string.topic_stretch_until, to, n)
}

/** A folded topic at the place its work happened: its name, where it stands, when, and how many messages it holds. One button; the state is in words as well as a dot. */
@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
fun TopicCardView(item: TopicItem.Card, lit: Boolean, onOpen: OpenTopic, modifier: Modifier = Modifier, onFix: (TopicRef) -> Unit = {}) {
    val state = stringResource(if (item.needsOwner) R.string.topic_state_needs_you else if (item.running) R.string.topic_state_running else R.string.topic_state_quiet)
    val whenWords = stretchWords(item.firstAt, item.lastActivityAt, item.count)
    val line = item.line.orEmpty()
    val label = stringResource(R.string.topic_card_label, item.topic.name, state, line, whenWords)
    val fixLabel = stringResource(R.string.topic_fix_action)
    Column(
        modifier.fillMaxWidth().clip(CardShape).background(if (lit) Mts.Surface200 else Mts.Surface100)
            .border(1.dp, if (item.needsOwner) Mts.Amber else Mts.Hairline, CardShape)
            .combinedClickable(role = Role.Button, onLongClickLabel = fixLabel, onLongClick = { onFix(item.topic) }) { onOpen(item.topic, item.firstMessageId.ifBlank { null }) }
            .semantics(mergeDescendants = true) { contentDescription = label }
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Topic, null, Modifier.size(16.dp), tint = Mts.Ink)
            Text(item.topic.name, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            when {
                item.needsOwner -> Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(8.dp).background(Mts.Amber, CircleShape))
                    Text(stringResource(R.string.topic_needs_you), style = HqType.Caption, color = Mts.Amber)
                }
                item.running -> Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Spinner(12)
                    Text(stringResource(R.string.topic_running), style = HqType.Caption, color = Mts.InkMuted)
                }
                else -> Box(Modifier.size(8.dp).background(Mts.Line, CircleShape))
            }
        }
        if (line.isNotBlank()) Text(line, style = HqType.BodySm, color = Mts.Ink)
        Text(whenWords, style = HqType.Caption, color = Mts.InkMuted)
    }
}

/** An earlier folded stretch of a topic: one small line at its own time. */
@Composable
fun TopicMarkerView(item: TopicItem.Marker, onOpen: OpenTopic, modifier: Modifier = Modifier) {
    val messages = messagesWords(item.count)
    val label = stringResource(R.string.topic_marker_label, item.topic.name, messages)
    Row(
        modifier.fillMaxWidth().heightIn(min = 48.dp).clip(CardShape).clickable(role = Role.Button) { onOpen(item.topic, item.firstMessageId.ifBlank { null }) }
            .semantics(mergeDescendants = true) { contentDescription = label }.padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Topic, null, Modifier.size(14.dp), tint = Mts.InkMuted)
        Text(stringResource(R.string.topic_marker_line, item.topic.name, messages), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Above each stretch of a settled topic, so its messages read under their #tag: "52 messages · settled 19 November". */
@Composable
fun TagHeaderView(item: TopicItem.TagHeader, onOpen: OpenTopic, modifier: Modifier = Modifier) {
    val date = remember(item.at) { TopicWords.longDate(item.at) }
    val settled = item.settledAt?.let { TopicWords.longDate(it) }.orEmpty()
    val line = when {
        item.messageCount > 0 && settled.isNotBlank() -> stringResource(R.string.topic_search_settled, settled, messagesWords(item.messageCount))
        item.messageCount > 0 -> messagesWords(item.messageCount)
        else -> stringResource(R.string.topic_tag_header_line, date)
    }
    val label = stringResource(R.string.topic_tag_header_label, item.topic.tag, date)
    Column(modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Mts.Hairline))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.heightIn(min = 48.dp).clip(CardShape).clickable(role = Role.Button) { onOpen(item.topic, null) }.semantics { contentDescription = label },
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(
                    "#${item.topic.tag}", style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.BrandBlue,
                    modifier = Modifier.border(1.dp, Mts.BrandBlue, RoundedCornerShape(6.dp)).padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }
            Text(line, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** Quiet neighbouring cards folded into one row: "5 topics", the newest names, and the part of the day. A tap lists the topics it names. */
@Composable
fun TopicGroupView(item: TopicItem.Group, onOpenGroup: (String) -> Unit, modifier: Modifier = Modifier) {
    val title = pluralStringResource(R.plurals.topic_group_title, item.count, item.count)
    val names = item.topics.joinToString(", ") { it.name }
    val extra = item.count - item.topics.size
    val shown = if (extra > 0) pluralStringResource(R.plurals.topic_group_more, extra, names, extra) else names
    val morning = stringResource(R.string.topic_part_morning)
    val midday = stringResource(R.string.topic_part_midday)
    val afternoon = stringResource(R.string.topic_part_afternoon)
    val evening = stringResource(R.string.topic_part_evening)
    val part = remember(item.lastAt, morning, midday, afternoon, evening) { TopicWords.dayPart(item.lastAt, Instant.now(), ZoneId.systemDefault(), morning, midday, afternoon, evening) }
    val label = stringResource(R.string.topic_group_label, title, shown, part)
    Row(
        modifier.fillMaxWidth().heightIn(min = 52.dp).clip(CardShape).border(1.dp, Mts.Hairline, CardShape)
            .clickable(role = Role.Button) { onOpenGroup(item.itemId) }.semantics(mergeDescendants = true) { contentDescription = label }
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(shown, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Text(part, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
        Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp), tint = Mts.InkMuted)
    }
}

/** "Today", "Monday": above the first card or group of a day. */
@Composable
fun DayLabelView(at: String, modifier: Modifier = Modifier) {
    val today = stringResource(R.string.topic_day_today)
    val yesterday = stringResource(R.string.topic_day_yesterday)
    val text = remember(at, today, yesterday) { TopicWords.dayLabel(at, Instant.now(), ZoneId.systemDefault(), today, yesterday) }
    if (text.isNotBlank()) Text(text, style = HqType.Caption, color = Mts.InkMuted, textAlign = TextAlign.Center, modifier = modifier.fillMaxWidth().padding(top = 4.dp))
}

/** "12 November · scrolled back": which day the reader is on while reading old history. A sighted aid only, so a screen reader skips it. */
@Composable
fun ScrolledBackLabel(date: String, modifier: Modifier = Modifier) {
    Text(
        stringResource(R.string.topic_scrolled_back, date), style = HqType.Caption, color = Mts.InkMuted, textAlign = TextAlign.Center,
        modifier = modifier.clip(RoundedCornerShape(12.dp)).background(Mts.Surface000).padding(horizontal = 10.dp, vertical = 4.dp).clearAndSetSemantics {},
    )
}

/** The list a group row opens: its topics by name, and where the rest are found. */
@Composable
fun TopicGroupSheet(group: TopicItem.Group, onOpen: OpenTopic, onClose: () -> Unit) {
    val title = pluralStringResource(R.plurals.topic_group_title, group.count, group.count)
    SheetFrame(onClose, top = null, scrolls = true) {
        Text(title, style = HqType.ScreenTitle, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        group.topics.forEach { t -> ActionRow(HqIcons.Topic, t.name, "#${t.tag}", { onClose(); onOpen(t, null) }) }
        if (group.count > group.topics.size) Text(stringResource(R.string.topic_group_sheet_note), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp))
        Box(Modifier.height(8.dp))
    }
}

/** "Away 1 h 04 min. Folded into 3 topics." between hairlines, with Undo when every fold of the return can be put back. */
@Composable
fun FoldLineView(folds: AwayFolds, busy: Boolean, onUndo: () -> Unit, modifier: Modifier = Modifier) {
    val (h, m) = remember(folds.away) { TopicAway.hoursAndMinutes(folds.away) }
    val time = if (h > 0) stringResource(R.string.topic_away_hm, h, "%02d".format(m)) else stringResource(R.string.topic_away_m, m)
    val line = stringResource(R.string.topic_away_head, time) + " " + pluralStringResource(R.plurals.topic_away_folded, folds.topics, folds.topics)
    Column(modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Mts.Hairline))
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(line, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.weight(1f))
            if (folds.undoable) Box(
                Modifier.heightIn(min = 48.dp).clip(CardShape).clickable(enabled = !busy, role = Role.Button, onClick = onUndo).padding(horizontal = 8.dp),
                contentAlignment = Alignment.Center,
            ) { Text(stringResource(R.string.undo), style = HqType.BodySmBold, color = if (busy) Mts.InkMuted else Mts.BrandBlue) }
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Mts.Hairline))
    }
}

/**
 * Under a reply that drew on other topics: "From <name>" opens that topic, and with one source "Continue there" opens it and puts the
 * cursor in the composer. The answer stays where it was asked.
 */
@Composable
fun FromTopicChips(topics: List<TopicRef>, onOpen: (TopicRef, Boolean) -> Unit, modifier: Modifier = Modifier) {
    androidx.compose.foundation.layout.Row(modifier.padding(top = 8.dp).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        topics.forEach { ref ->
            val label = stringResource(R.string.topic_from_label, ref.name)
            Row(
                Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button, onClickLabel = label) { onOpen(ref, false) }.padding(horizontal = 12.dp).semantics { contentDescription = label },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(HqIcons.Topic, null, Modifier.size(16.dp), tint = Mts.InkMuted)
                Text(stringResource(R.string.topic_from_chip, ref.name), style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (topics.size == 1) Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button) { onOpen(topics[0], true) }.padding(horizontal = 14.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.topic_continue_there), style = HqType.BodySmBold, color = Mts.BrandBlue, maxLines = 1)
        }
    }
}
