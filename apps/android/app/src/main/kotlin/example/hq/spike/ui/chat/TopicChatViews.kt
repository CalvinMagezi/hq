package example.hq.spike.ui.chat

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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicRef
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val PillShape = RoundedCornerShape(24.dp)

/** Over a topic's chat: the way back to the list, its name, and the way to everything said about it, what was filed from main included. */
@Composable
fun TopicChatBar(topic: TopicRef, onBack: () -> Unit, onHistory: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onBack, Modifier.size(48.dp)) { Icon(HqIcons.ArrowBack, stringResource(R.string.topic_chat_back), Modifier.size(24.dp), tint = Mts.Ink) }
        Text(topic.name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { heading() })
        val history = stringResource(R.string.topic_chat_history)
        Box(
            Modifier.heightIn(min = 48.dp).clip(PillShape).clickable(role = Role.Button, onClick = onHistory).padding(horizontal = 8.dp),
            contentAlignment = Alignment.Center,
        ) { Text(history, style = HqType.BodySmBold, color = Mts.BrandBlue) }
    }
}

/** The top of a topic's own chat: where the topic stands, the way to what was said before, and what writing here does. */
@Composable
fun TopicChatIntro(detail: TopicDetail?, blocks: BlockActions, onRead: () -> Unit) {
    val said = detail?.topic?.messageCount ?: 0
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        TopicStandsBox(detail, blocks)
        if (said > 0) {
            Box(
                Modifier.heightIn(min = 48.dp).clip(PillShape).border(1.dp, Mts.Line, PillShape).clickable(role = Role.Button, onClick = onRead).padding(horizontal = 20.dp),
                contentAlignment = Alignment.Center,
            ) { Text(pluralStringResource(R.plurals.topic_chat_read, said, said), style = HqType.BodySmBold, color = Mts.Ink) }
        }
        // Before HQ has answered, nothing is claimed about what was said.
        if (detail != null) Text(stringResource(if (said > 0) R.string.topic_chat_lead else R.string.topic_chat_lead_new), style = HqType.BodySm, color = Mts.InkMuted)
    }
}

/** A topic's chat with nothing written in it yet: the intro alone, over the box. */
@Composable
fun EmptyTopicChat(detail: TopicDetail?, blocks: BlockActions, onRead: () -> Unit) {
    // A long summary scrolls; the end of it, beside the box, is what shows first.
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState(Int.MAX_VALUE)).padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.Bottom) {
        TopicChatIntro(detail, blocks, onRead)
    }
}
