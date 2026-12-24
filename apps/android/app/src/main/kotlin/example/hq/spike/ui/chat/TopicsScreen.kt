package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicState
import example.hq.spike.ui.shell.NothingYet
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.shell.ReselectEffect
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant

/** The Topics tab: a search field, what waits on the owner, what HQ is working on, the recent topics, and settled ones behind one tap. A tap opens the topic's chat. */
@Composable
fun TopicsScreen(topics: TopicsUi, onOpen: (TopicRef) -> Unit, onRefresh: () -> Unit, onSettings: () -> Unit) {
    // Read again each time the tab comes up: a topic may have settled, or a helper finished, with no event for it.
    LaunchedEffect(Unit) { onRefresh() }
    val all = topics.list.topics
    when {
        topics.config?.enabled == false -> NothingYet(stringResource(R.string.place_topics), stringResource(R.string.topic_err_topics_off), stringResource(R.string.topic_list_open_settings), onSettings)
        all == null && topics.list.failed -> NothingYet(stringResource(R.string.place_topics), stringResource(R.string.topic_list_failed), stringResource(R.string.topic_retry), onRefresh)
        all == null -> Note(stringResource(R.string.topic_list_loading))
        all.isEmpty() -> NothingYet(stringResource(R.string.place_topics), stringResource(R.string.topic_list_empty))
        else -> Topics(all, topics.chats, onOpen)
    }
}

@Composable
private fun Topics(all: List<Topic>, chats: List<Topic>, onOpen: (TopicRef) -> Unit) {
    var settled by rememberSaveable { mutableStateOf(false) }
    var query by rememberSaveable { mutableStateOf("") }
    val list = rememberLazyListState()
    ReselectEffect(Place.Topics, list)
    val shown = remember(all, chats, query) { TopicListRules.sections(TopicListRules.matching(all, query), chats) }
    val now = remember(all) { Instant.now() }
    Column(Modifier.fillMaxSize()) {
        TopicSearchField(query, R.string.topic_list_search) { query = it }
        LazyColumn(Modifier.fillMaxWidth().weight(1f), state = list) {
            if (query.isBlank()) item(key = "about") { Note(stringResource(R.string.topic_list_about)) }
            if (shown.none) item(key = "none") { Note(stringResource(R.string.topic_list_none)) }
            group(R.string.topic_needs_you, shown.needs, now, onOpen)
            group(R.string.topic_list_working, shown.working, now, onOpen)
            group(R.string.topic_list_recent, shown.recent, now, onOpen)
            if (shown.settled.isNotEmpty()) {
                // A search shows what it found: settled topics are not hidden from it.
                if (query.isNotBlank()) item(key = "settled") { GroupTitle(stringResource(R.string.topic_list_settled)) }
                else item(key = "settled") {
                    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { settled = !settled }.padding(horizontal = 16.dp), contentAlignment = Alignment.CenterStart) {
                        Text("${stringResource(R.string.topic_list_settled)} ${shown.settled.size}", style = HqType.Group, color = Mts.InkMuted)
                    }
                }
                if (settled || query.isNotBlank()) items(shown.settled, key = { it.id }) { TopicRow(it, now, onOpen) }
            }
        }
    }
}

private fun LazyListScope.group(title: Int, topics: List<Topic>, now: Instant, onOpen: (TopicRef) -> Unit) {
    if (topics.isEmpty()) return
    item(key = "title-$title") { GroupTitle(stringResource(title)) }
    items(topics, key = { it.id }) { TopicRow(it, now, onOpen) }
}

@Composable
private fun GroupTitle(text: String) {
    Text(text.uppercase(), style = HqType.Group, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp).semantics { heading() })
}

/** One topic: its name with a mark for what waits or runs, where it stands in a line or two, and its size and date. */
@Composable
private fun TopicRow(topic: Topic, now: Instant, onOpen: (TopicRef) -> Unit) {
    val messages = pluralStringResource(R.plurals.topic_messages, topic.messageCount, topic.messageCount)
    val facts = if (topic.state == TopicState.Settled) stringResource(R.string.topic_search_settled, TopicWords.shortDate(topic.settledAt ?: topic.lastActivityAt), messages)
    else stringResource(R.string.topic_search_active, TopicWords.shortDate(topic.lastActivityAt), messages)
    val stands = remember(topic.line) { TopicPages.stands(topic.line) }
    Column(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(role = Role.Button) { onOpen(topic.ref) }.padding(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            // Said by the heading over the row too, so the marks are for the eye only.
            if (TopicListRules.needs(topic)) Text("!", style = HqType.BodyBold, color = Mts.Amber)
            else if (TopicListRules.running(topic)) Box(Modifier.size(8.dp).background(Mts.BrandGreen, CircleShape))
            Text(topic.name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            if (TopicListRules.isNew(topic, now)) NewMark()
        }
        if (stands != null) Text(stands, style = HqType.BodySm, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(stringResource(R.string.topic_search_hit, topic.tag, facts), style = HqType.Caption, color = Mts.InkMuted)
    }
}

@Composable
private fun NewMark() {
    val shape = RoundedCornerShape(8.dp)
    Box(Modifier.clip(shape).border(1.dp, Mts.Line, shape).padding(horizontal = 6.dp, vertical = 1.dp)) {
        Text(stringResource(R.string.topic_list_new), style = HqType.Caption, color = Mts.Ink)
    }
}

@Composable
private fun Note(text: String) {
    Text(text, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp))
}
