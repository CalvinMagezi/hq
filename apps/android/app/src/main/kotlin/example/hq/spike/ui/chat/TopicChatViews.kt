package example.hq.spike.ui.chat

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.LinkedTask
import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicSaidLine
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.ui.search.SearchWords
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val PillShape = RoundedCornerShape(24.dp)

/** Over a topic's chat: the way back to the list, its name, and the way to everything said about it, what was filed from main included. */
@Composable
fun TopicChatBar(topic: TopicRef, onBack: () -> Unit, onHistory: (() -> Unit)?) {
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onBack, Modifier.size(48.dp)) { Icon(HqIcons.ArrowBack, stringResource(R.string.topic_chat_back), Modifier.size(24.dp), tint = Mts.Ink) }
        Text(topic.name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { heading() })
        if (onHistory != null) {
            val history = stringResource(R.string.topic_chat_history)
            Box(
                Modifier.heightIn(min = 48.dp).clip(PillShape).clickable(role = Role.Button, onClick = onHistory).padding(horizontal = 8.dp),
                contentAlignment = Alignment.Center,
            ) { Text(history, style = HqType.BodySmBold, color = Mts.BrandBlue) }
        }
    }
}

/** A topic just tapped whose chat is still being made: its name and the way back, at once. */
@Composable
fun TopicOpening(topic: TopicRef, onBack: () -> Unit) {
    BackHandler(onBack = onBack)
    Column(Modifier.fillMaxSize()) {
        TopicChatBar(topic, onBack, onHistory = null)
        Text(stringResource(R.string.topic_loading), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.fillMaxWidth().padding(24.dp), textAlign = TextAlign.Center)
    }
}

/**
 * The top of a topic's own chat: where the topic stands, and the way to what was said before what is shown. While the conversation itself is not
 * on screen ([shown] false: not read yet, or nothing said) it also carries what is still open, the last words and what writing here does.
 * [onRead] opens all of it, at a message when one is named.
 */
@Composable
fun TopicChatIntro(detail: TopicDetail?, blocks: BlockActions, onSay: (String) -> Unit, shown: Boolean = false, moreBefore: Boolean = false, onRead: (String?) -> Unit) {
    val said = detail?.topic?.messageCount ?: 0
    val recent = detail?.recent.orEmpty()
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (!shown) OpenWorkBox(detail?.tasks.orEmpty(), onSay)
        TopicStandsBox(detail, blocks)
        if (!shown && recent.isNotEmpty()) LastSaid(recent, onRead)
        // With the last words on screen, "History" in the bar is the way to the rest, and the box below speaks for itself.
        else if (said > 0 && (!shown || moreBefore)) {
            Box(
                Modifier.heightIn(min = 48.dp).clip(PillShape).border(1.dp, Mts.Line, PillShape).clickable(role = Role.Button) { onRead(null) }.padding(horizontal = 20.dp),
                contentAlignment = Alignment.Center,
            ) { Text(pluralStringResource(R.plurals.topic_chat_read, said, said), style = HqType.BodySmBold, color = Mts.Ink) }
        }
        // Before HQ has answered, nothing is claimed about what was said.
        if (!shown && detail != null && recent.isEmpty()) Text(stringResource(if (said > 0) R.string.topic_chat_lead else R.string.topic_chat_lead_new), style = HqType.BodySm, color = Mts.InkMuted)
    }
}

/** Where the talk was left in the main chat: who said what, each opening the topic's history at that message. */
@Composable
private fun LastSaid(lines: List<TopicSaidLine>, onOpen: (String?) -> Unit) {
    val w = rememberWords()
    Column(Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.topic_last_said).uppercase(), style = HqType.Group, color = Mts.InkMuted, modifier = Modifier.semantics { heading() })
        lines.forEach { line ->
            val day = SearchWords.whenWords(w, line.createdAt, java.time.Instant.now()).orEmpty()
            Column(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { onOpen(line.messageId) }.padding(vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(remember(line) { Plain.preview(line.text) }, style = HqType.BodySm, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(stringResource(if (line.byOwner) R.string.topic_list_said_you else R.string.topic_list_said_hq, day), style = HqType.Caption, color = Mts.InkMuted)
            }
        }
    }
}

/** Ready messages: a tap sends exactly the words on it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TopicStarterRow(items: List<String>, onSay: (String) -> Unit, modifier: Modifier = Modifier) {
    val label = stringResource(R.string.topic_starters_label)
    FlowRow(
        modifier.fillMaxWidth().semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp),
    ) { items.forEach { text -> QuickButton(text, filled = true) { onSay(text) } } }
}

/** A topic's chat with nothing written in it yet: the intro and the ready messages, over the box. */
@Composable
fun EmptyTopicChat(detail: TopicDetail?, blocks: BlockActions, onSay: (String) -> Unit, onRead: (String?) -> Unit) {
    // It reads as a page from the top: what is open comes first. The ready messages stay in reach beside the box.
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { TopicChatIntro(detail, blocks, onSay, onRead = onRead) }
        detail?.starters?.takeIf { it.after == null && it.items.isNotEmpty() }?.let { TopicStarterRow(it.items, onSay) }
    }
}

/** When an open topic chat offers ready messages under its last words. */
object TopicStart {
    fun under(s: ChatUiState): List<String> {
        val starters = s.topics.chatDetail?.starters ?: return emptyList()
        // Nothing written in this chat yet, under what was said elsewhere: the ready messages that stand for an empty chat.
        val last = s.messages.lastOrNull() ?: return if (s.quiet && TopicThread.shows(s.topics.chatPast) && starters.after == null) starters.items else emptyList()
        // What the last reply itself offers is the better answer to it.
        return if (s.quiet && last.id == starters.after && QuickReplies.stateOf(s.messages, last) == null) starters.items else emptyList()
    }

    /** The tasks to keep beside the box while the conversation is on screen and no reply is being written. */
    fun open(s: ChatUiState): List<LinkedTask> =
        if (!s.quiet || !TopicThread.shows(s.topics.chatPast)) emptyList() else TopicOpenWork.left(s.topics.chatDetail?.tasks.orEmpty())

    private val ChatUiState.quiet: Boolean get() = topics.chat != null && !running && live == null && !failed && !hasNewer && pickless

    private val ChatUiState.pickless: Boolean get() = topics.pick == null && topics.page == null
}
