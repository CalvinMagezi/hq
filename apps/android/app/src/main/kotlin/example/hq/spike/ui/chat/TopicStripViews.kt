package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicState
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val ChipShape = RoundedCornerShape(24.dp)
private val CHIP_WORDS = 168.dp

/**
 * Where am I, and what else is going: the main chat and the topic chats on one line. A dot is a reply running, "!" waits on the
 * owner: shapes as well as colour, and both are said aloud.
 */
@Composable
fun TopicStrip(topics: TopicsUi, inMain: Boolean, onMain: () -> Unit, onOpen: (TopicRef) -> Unit, onAll: () -> Unit) {
    val current = topics.chat
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 2.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Chip(stringResource(R.string.topic_strip_main), on = inMain, label = null, onClick = onMain)
        TopicStripRules.strip(topics.chats, current).forEach { t ->
            val said = when {
                t.needs -> stringResource(R.string.topic_strip_needs, t.ref.name)
                t.running -> stringResource(R.string.topic_strip_running, t.ref.name)
                else -> t.ref.name
            }
            Chip("#${t.ref.tag}", on = current?.id == t.ref.id, label = said, onClick = { onOpen(t.ref) }) {
                if (t.needs) Text("!", style = HqType.BodySmBold, color = Mts.Amber)
                else if (t.running) Box(Modifier.size(8.dp).background(Mts.Ink, CircleShape))
            }
        }
        val all = stringResource(R.string.topic_strip_all)
        Box(
            Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = all, onClick = onAll).semantics { contentDescription = all },
            contentAlignment = Alignment.Center,
        ) { Icon(HqIcons.Topic, null, Modifier.size(22.dp), tint = Mts.Ink) }
    }
}

/** A 48 dp target holding a 32 dp chip. [label] is what a screen reader says in place of the words shown. */
@Composable
private fun Chip(text: String, on: Boolean, label: String?, onClick: () -> Unit, mark: @Composable () -> Unit = {}) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(ChipShape).clickable(role = Role.Tab, onClick = onClick).semantics { selected = on; if (label != null) contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            Modifier.heightIn(min = 32.dp).clip(ChipShape).background(if (on) Mts.Surface200 else Mts.Surface000).border(1.dp, if (on) Mts.Ink else Mts.Line, ChipShape).padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            // A long tag is cut with dots, so the next topic still shows on the line.
            Text(text, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = CHIP_WORDS))
            mark()
        }
    }
}

/** Over a topic's chat: its tag and name, and the way to everything said about it, what was filed from main included. */
@Composable
fun TopicChatBar(topic: TopicRef, onHistory: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(topic.name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { heading() })
        val history = stringResource(R.string.topic_chat_history)
        Box(
            Modifier.heightIn(min = 48.dp).clip(ChipShape).clickable(role = Role.Button, onClick = onHistory).padding(horizontal = 8.dp),
            contentAlignment = Alignment.Center,
        ) { Text(history, style = HqType.BodySmBold, color = Mts.BrandBlue) }
    }
}

/** Every topic in one sheet: running and waiting ones first, then recent ones; settled ones behind one tap. */
@Composable
fun TopicListSheet(list: TopicList, chats: List<Topic>, onOpen: (TopicRef) -> Unit, onClose: () -> Unit) {
    var settled by rememberSaveable { mutableStateOf(false) }
    SheetFrame(onClose, top = 96.dp) {
        Text(stringResource(R.string.topic_list_title), style = HqType.ScreenTitle, color = Mts.Ink, modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 8.dp).semantics { heading() })
        val topics = list.topics
        when {
            list.failed -> Note(stringResource(R.string.topic_failed))
            topics == null -> Note(stringResource(R.string.topic_loading))
            topics.isEmpty() -> Note(stringResource(R.string.topic_list_empty))
            else -> {
                val sections = TopicStripRules.sections(topics, chats)
                LazyColumn(Modifier.fillMaxWidth()) {
                    group(R.string.topic_running, sections.running, onOpen)
                    group(R.string.topic_list_recent, sections.recent, onOpen)
                    if (sections.settled.isNotEmpty()) {
                        item(key = "settled") {
                            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { settled = !settled }.padding(horizontal = 24.dp), contentAlignment = Alignment.CenterStart) {
                                Text("${stringResource(R.string.topic_list_settled)} ${sections.settled.size}", style = HqType.Group, color = Mts.InkMuted)
                            }
                        }
                        if (settled) items(sections.settled, key = { it.id }) { TopicRow(it, onOpen) }
                    }
                }
            }
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.group(title: Int, topics: List<Topic>, onOpen: (TopicRef) -> Unit) {
    if (topics.isEmpty()) return
    item(key = "title-$title") {
        Text(stringResource(title).uppercase(), style = HqType.Group, color = Mts.InkMuted, modifier = Modifier.padding(start = 24.dp, top = 12.dp, bottom = 4.dp))
    }
    items(topics, key = { it.id }) { TopicRow(it, onOpen) }
}

@Composable
private fun TopicRow(topic: Topic, onOpen: (TopicRef) -> Unit) {
    val messages = pluralStringResource(R.plurals.topic_messages, topic.messageCount, topic.messageCount)
    val line = if (topic.state == TopicState.Settled) stringResource(R.string.topic_search_settled, TopicWords.shortDate(topic.settledAt ?: topic.lastActivityAt), messages)
    else stringResource(R.string.topic_search_active, TopicWords.shortDate(topic.lastActivityAt), messages)
    val state = if (TopicStripRules.needs(topic)) stringResource(R.string.topic_needs_you) else if (TopicStripRules.running(topic)) stringResource(R.string.topic_running) else null
    ActionRow(HqIcons.Topic, topic.name, listOfNotNull(state, "#${topic.tag}", line).joinToString(" · "), { onOpen(topic.ref) })
}

@Composable
private fun Note(text: String) {
    Text(text, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 24.dp, vertical = 16.dp))
}
