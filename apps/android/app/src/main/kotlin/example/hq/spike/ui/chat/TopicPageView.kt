package example.hq.spike.ui.chat

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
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
import androidx.compose.ui.unit.em
import example.hq.spike.R
import example.hq.spike.data.TopicDetail
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.ReplyBody
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** The messages of a topic page as the list draws them: what the server sent, then what was written here that it has not caught up with. */
object TopicPages {
    /**
     * What follows the page's own messages: everything the chat appended after [TopicPage.afterId] (the question just sent, the reply that just
     * finished), and the messages waiting on the phone for this topic. A waiting message of the main chat is not drawn here.
     */
    fun tail(messages: List<UiMessage>, page: TopicPage): List<UiMessage> {
        val at = page.afterId?.let { id -> messages.indexOfFirst { it.id == id } } ?: -1
        val held = page.messages.mapTo(HashSet<String>()) { it.id }
        // The anchor is gone (the chat was read again): only what is still waiting on the phone for this topic is added.
        val after = if (at >= 0) messages.drop(at + 1) else messages.filter { it.queued }
        return after.filter { it.id !in held && (!it.queued || it.topic == page.topic.id) }
    }

    /** The last message that is neither waiting nor a send in flight: the place [tail] counts from. */
    fun anchor(messages: List<UiMessage>): String? = messages.lastOrNull { !it.queued && !it.sending && !it.id.startsWith("local-") && !it.id.startsWith("streamed-") }?.id

    /** The chips under the title: pull requests, tasks and helpers that belong to the topic, each only when there are some. */
    fun chipCounts(detail: TopicDetail?): Triple<Int, Int, Int> =
        if (detail == null) Triple(0, 0, 0) else Triple(detail.pullRequests.size, detail.tasks.size, detail.sessions.size)

    /** "Where it stands" for reading: the message codes HQ's own model looks things up by, "(m:1a2b3c4d)", are left out. */
    fun stands(summary: String?): String? = summary?.replace(MESSAGE_CODES, "")?.trim()?.takeIf { it.isNotEmpty() }

    private val MESSAGE_CODES = Regex("[ \\t]*[(\\[]\\s*(?:[mf]:[0-9a-fA-F]{6,}[\\s,;]*)+[)\\]]")
}

/**
 * One topic as a page over the chat (board T-Phone-Thread): its name and size, the links it holds, where it stands, and its own messages across
 * every stretch. The chat is kept underneath, so Back returns to the place the reader left. The box below is the chat's, and what it sends is filed here.
 */
@Composable
fun TopicPageView(state: ChatUiState, page: TopicPage, actions: ChatActions, blocks: BlockActions, modifier: Modifier = Modifier) {
    val coveredBySheet = state.pressed != null || state.used != null || state.addOpen || state.picker != null || state.page != null || state.note != null || state.topics.groupOpen != null || state.sessions.open || state.export != null
    BackHandler(enabled = !coveredBySheet, onBack = actions.onCloseTopic)
    Column(modifier.fillMaxSize().background(Mts.Surface000)) {
        TopicHeader(page, actions.onCloseTopic) { actions.topicEdits.onOpenFix(page.topic) }
        when (page.phase) {
            TopicPhase.Loading -> Centered { Text(stringResource(R.string.topic_loading), style = HqType.BodySm, color = Mts.InkMuted) }
            TopicPhase.Failed -> Centered {
                Text(stringResource(R.string.topic_failed), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
                RetryButton(R.string.topic_retry, actions.onRetryTopic)
            }
            TopicPhase.Gone -> Centered { Text(stringResource(R.string.topic_gone), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center) }
            TopicPhase.Ready -> TopicMessages(state, page, actions, blocks)
        }
    }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Column(Modifier.fillMaxSize().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically)) { content() }
}

@Composable
private fun RetryButton(label: Int, onClick: () -> Unit) {
    val shape = RoundedCornerShape(24.dp)
    Box(
        Modifier.heightIn(min = 48.dp).clip(shape).border(1.dp, Mts.Line, shape).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 20.dp),
        contentAlignment = Alignment.Center,
    ) { Text(stringResource(label), style = HqType.BodySmBold, color = Mts.Ink) }
}

/** Back, the topic's name, and "Topic · 52 messages". */
@Composable
private fun TopicHeader(page: TopicPage, onBack: () -> Unit, onFix: () -> Unit) {
    val count = page.detail?.topic?.messageCount ?: 0
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(
            Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = stringResource(R.string.topic_back_main), onClick = onBack),
            contentAlignment = Alignment.Center,
        ) { Icon(HqIcons.ArrowBack, null, Modifier.size(24.dp), tint = Mts.Ink) }
        Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
            Text(page.topic.name, style = HqType.ScreenTitle, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
            if (count > 0) Text(pluralStringResource(R.plurals.topic_head_meta, count, count), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
            else Text(stringResource(R.string.topic_word), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
        }
        val fixLabel = stringResource(R.string.topic_fix_action)
        Box(
            Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = fixLabel, onClick = onFix).semantics { contentDescription = fixLabel },
            contentAlignment = Alignment.Center,
        ) { Icon(HqIcons.Edit, null, Modifier.size(22.dp), tint = Mts.Ink) }
    }
}

@Composable
private fun TopicMessages(state: ChatUiState, page: TopicPage, actions: ChatActions, blocks: BlockActions) {
    val shown = remember(state.messages, page.messages, page.afterId) { page.messages + TopicPages.tail(state.messages, page) }
    val view = remember(shown, state.editing, state.offline, state.running) { MessageContext(shown, state.editing, state.offline, state.running) }
    val newestFirst = remember(shown) { WorkRows.build(shown).asReversed() }
    val movePick = state.topics.pick?.takeIf { it.mode == PickMode.Move }
    val opened = remember { mutableStateMapOf<String, Boolean>() }
    val list = rememberLazyListState()
    var lit by remember { androidx.compose.runtime.mutableStateOf<String?>(null) }
    // Opened from a card or a search hit: the list scrolls to that message and marks it for a moment.
    LaunchedEffect(page.focus, page.phase) {
        val id = page.focus?.id ?: return@LaunchedEffect
        val at = WorkRows.indexOfMessage(newestFirst, id)
        if (at < 0) return@LaunchedEffect
        (newestFirst[at] as? ChatItem.Work)?.let { opened[it.key] = true }
        list.scrollToItem(at + (if (state.live != null) 1 else 0), -list.layoutInfo.viewportSize.height / 3)
        lit = id
        kotlinx.coroutines.delay(LIT_MS)
        lit = null
    }
    LaunchedEffect(list, page.older, page.topic.id) {
        snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }
            .collect { (last, total) -> if (last != null && last >= total - AHEAD) actions.onTopicOlder() }
    }
    LaunchedEffect(list, page.newer, page.topic.id) {
        if (page.newer == null) return@LaunchedEffect
        snapshotFlow { list.firstVisibleItemIndex }.collect { if (it <= AHEAD) actions.onTopicNewer() }
    }
    // A message of mine, or the reply being written, brings the reader to the bottom when they were already there.
    LaunchedEffect(shown.size, state.live != null) { if (list.firstVisibleItemIndex <= AHEAD) list.scrollToItem(0) }
    Column(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth(), state = list, reverseLayout = true, contentPadding = PaddingValues(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom),
        ) {
            state.live?.let { item(key = "live") { LiveReplyBubble(it, blocks) } }
            items(newestFirst, key = { it.key }) { entry ->
                when (entry) {
                    is ChatItem.Bubble -> PickableMessage(entry.message.id, TopicPicks.pickable(entry.message), movePick, actions.topicEdits.onToggle) {
                        MessageItem(entry.message, view, actions, blocks, lit = entry.message.id == lit)
                    }
                    is ChatItem.Work -> WorkRowView(entry, WorkRows.info(state.sessions.sessions, entry.sessionId), opened[entry.key] == true, { opened[entry.key] = opened[entry.key] != true }, blocks)
                    is ChatItem.Topic, is ChatItem.Day, is ChatItem.Fold -> {}
                }
            }
            // The top of the list: what the topic holds, where it stands, and why edit is off here.
            item(key = "head") { TopicTop(page, blocks) }
        }
        // With topic chats a message from here does not wait for the chat underneath.
        if (!state.topics.hasChats && state.running && state.live != null || state.offline) QueueNote(state)
    }
}

/** "HQ is replying in main. This sends when it finishes.": what a message written here will do right now. */
@Composable
private fun QueueNote(state: ChatUiState) {
    if (!state.running && !state.offline) return
    Text(
        stringResource(R.string.topic_queue_note), style = HqType.Caption, color = Mts.InkMuted,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
    )
}

/** The chips, "Where it stands" and the note that edit is off, above the first message. */
@Composable
private fun TopicTop(page: TopicPage, blocks: BlockActions) {
    val (prs, tasks, helpers) = remember(page.detail) { TopicPages.chipCounts(page.detail) }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (prs + tasks + helpers > 0) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (prs > 0) Pill(pluralStringResource(R.plurals.topic_chip_prs, prs, prs))
                if (tasks > 0) Pill(pluralStringResource(R.plurals.topic_chip_tasks, tasks, tasks))
                if (helpers > 0) Pill(pluralStringResource(R.plurals.topic_chip_helpers, helpers, helpers))
            }
        }
        TopicStandsBox(page.detail, blocks)
        Text(stringResource(R.string.topic_edit_off), style = HqType.Caption, color = Mts.InkMuted)
    }
}

/** "Where it stands", as HQ last wrote it. Nothing until it has. */
@Composable
internal fun TopicStandsBox(detail: TopicDetail?, blocks: BlockActions) {
    val summary = remember(detail) { TopicPages.stands(detail?.summary) } ?: return
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(stringResource(R.string.topic_where_it_stands).uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted)
        ReplyBody(summary, blocks)
    }
}

/** A count that is a fact, not a button: it names what the topic holds and does nothing when tapped. */
@Composable
private fun Pill(text: String) {
    val shape = RoundedCornerShape(24.dp)
    Box(Modifier.heightIn(min = 32.dp).clip(shape).border(1.dp, Mts.Line, shape).padding(horizontal = 14.dp), contentAlignment = Alignment.Center) {
        Text(text, style = HqType.ToolLine, color = Mts.Ink)
    }
}

private const val LIT_MS = 2_000L
private const val AHEAD = 3
