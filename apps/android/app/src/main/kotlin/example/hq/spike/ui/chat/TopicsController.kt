package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.StoredMessage
import example.hq.spike.data.TOPICS_PAGE
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicsView
import example.hq.spike.data.locateTopic
import example.hq.spike.data.topicDetail
import example.hq.spike.data.topicMessages
import example.hq.spike.data.topicsConfig
import example.hq.spike.data.topicsView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What opening the chat at one message needs when topics are on: the page around it and the item that stands for it. */
class TopicsAround(val view: TopicsView, val itemId: String?)

/**
 * The topics of the main chat: asking whether this HQ has them, reading the mixed list (docs/TOPICS_CONTRACT.md section 3), paging it,
 * and the topic opened as a page. With topics off, or on an HQ that has none, nothing here runs and the chat is the flat chat it was.
 */
class TopicsController(
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
    private val mainThread: () -> String?,
    private val toUi: (StoredMessage) -> UiMessage,
    private val strip: (List<UiMessage>) -> List<UiMessage>,
) {
    private var pageNonce = 0
    private var probed = false

    /** True when the open chat is the main chat and topics are on: it is read through the mixed list. */
    fun feeds(threadId: String?): Boolean = threadId != null && threadId == mainThread() && state.value.topics.on

    /** Asks whether this HQ has topics and whether they are on. A failure keeps what was known; an HQ with no route turns the topic UI off. */
    suspend fun probe(force: Boolean = false) {
        if (probed && !force) return
        val config = try { client.topicsConfig() } catch (e: HqUnavailable) { return }
        probed = true
        state.update {
            val off = config?.enabled != true
            // Turning off clears everything drawn, so the chat reads as the flat chat at once; the caller reads the flat list again.
            it.copy(topics = if (off) TopicsUi(config = config, offerGone = it.topics.offerGone) else it.topics.copy(config = config))
        }
    }

    /**
     * The newest items of the main chat. A reader who has scrolled back keeps what they have loaded: the list is asked for as many items as are held,
     * so a refetch never shortens it. [fresh] asks for one page only (back to the latest). Null when HQ did not answer and nothing changed, else the messages now shown.
     */
    suspend fun loadLatest(threadId: String, fresh: Boolean = false, raw: ((String) -> Unit)? = null): List<UiMessage>? {
        val held = state.value.topics.items.size
        val limit = if (fresh) TOPICS_PAGE else held.coerceIn(TOPICS_PAGE, MAX_ITEMS)
        val view = try { client.topicsView(threadId, limit, raw = raw) } catch (e: HqUnavailable) { return null }
        val shown = strip(view.messages.map(toUi))
        state.update {
            // An old place opened from a search result stays until the way back to the latest is taken.
            if (it.threadId != threadId || (it.hasNewer && !fresh)) return@update it
            val unsaved = MessageSendState.unsavedLocals(it.messages, shown)
            it.copy(
                messages = shown + unsaved, hasOlder = view.older != null, hasNewer = false,
                topics = it.topics.copy(items = view.items, rev = view.rev, older = view.older, newer = null),
            )
        }
        return shown
    }

    /** The next older page, by the cursor the last answer gave. */
    suspend fun loadOlder(threadId: String) {
        val cursor = state.value.topics.older ?: return
        val view = try { client.topicsView(threadId, before = cursor) } catch (e: HqUnavailable) { return }
        val older = strip(view.messages.map(toUi))
        state.update {
            if (it.threadId != threadId) it
            else it.copy(
                messages = older.filter { m -> it.messages.none { x -> x.id == m.id } } + it.messages, hasOlder = view.older != null,
                topics = it.topics.copy(items = TopicItems.prepend(view.items, it.topics.items), older = view.older),
            )
        }
    }

    /** The next newer page while an old place is open. True when it reached the latest. */
    suspend fun loadNewer(threadId: String): Boolean {
        val cursor = state.value.topics.newer ?: return true
        val view = try { client.topicsView(threadId, after = cursor) } catch (e: HqUnavailable) { return false }
        val newer = strip(view.messages.map(toUi))
        var reached = false
        state.update {
            if (it.threadId != threadId || !it.hasNewer) it
            else {
                reached = view.newer == null
                it.copy(
                    messages = it.messages + newer.filter { m -> it.messages.none { x -> x.id == m.id } }, hasNewer = view.newer != null,
                    topics = it.topics.copy(items = TopicItems.append(it.topics.items, view.items), newer = view.newer),
                )
            }
        }
        return reached
    }

    /** The page that holds [messageId] (the message, or the card that hides it) and the item that stands for it. Throws HqUnavailable like the flat window. */
    suspend fun around(threadId: String, messageId: String): TopicsAround {
        val itemId = try { client.locateTopic(messageId).itemId } catch (e: HqUnavailable) { null }
        return TopicsAround(client.topicsView(threadId, around = messageId), itemId)
    }

    /** The state fields an old place from [around] sets, so the caller's one update stays one update. */
    fun placed(topics: TopicsUi, around: TopicsAround): TopicsUi =
        topics.copy(items = around.view.items, rev = around.view.rev, older = around.view.older, newer = around.view.newer)

    /** A `topics:sync` for the open chat: what this phone shows is read again when the server's counter is ahead. */
    fun onSync(event: ChatEvent.TopicsSync) {
        val s = state.value
        if (!s.topics.on || (event.threadId != null && event.threadId != s.threadId) || event.rev <= s.topics.rev) return
        refresh()
    }

    /** Reads the list and the open page again. A reader in an old place is left where they are. */
    fun refresh() {
        val id = state.value.threadId ?: return
        scope.launch {
            if (feeds(id)) loadLatest(id)
            refreshPage()
            state.value.topics.chat?.let { readPast(it) }
        }
    }

    /** What was said about the topic of the open chat. When HQ does not answer, what is already shown stays. */
    suspend fun readPast(ref: TopicRef) {
        val view = try { client.topicMessages(ref.id) } catch (e: HqUnavailable) { return }
        val past = TopicPast(ref.id, strip(view.messages.map(toUi)).map(TopicThread::elsewhere), older = view.older != null)
        state.update { if (it.topics.chat?.id == ref.id) it.copy(topics = it.topics.copy(chatPast = past)) else it }
    }

    fun openGroup(itemId: String) = state.update { it.copy(topics = it.topics.copy(groupOpen = itemId)) }

    fun closeGroup() = state.update { it.copy(topics = it.topics.copy(groupOpen = null)) }

    /** Opens a topic as a page over the chat, at [messageId] when it is given. The chat under it keeps its place. */
    fun openTopic(ref: TopicRef, messageId: String?) {
        val focus = messageId?.let { Focus(it, ++pageNonce) }
        state.update { it.copy(topics = it.topics.copy(groupOpen = null, page = TopicPage(ref, focus = focus, afterId = TopicPages.anchor(it.messages)))) }
        scope.launch { loadPage(ref, messageId) }
    }

    /** Closing the page also ends picking messages to move out of it: there is nothing left to pick from. */
    fun closeTopic() = state.update { s -> s.copy(topics = s.topics.copy(page = null, pick = s.topics.pick?.takeIf { it.mode != PickMode.Move })) }

    private suspend fun loadPage(ref: TopicRef, around: String?) {
        val view = try { client.topicMessages(ref.id, around = around) } catch (e: HqUnavailable) {
            pageFailed(ref, if (e.status == HTTP_NOT_FOUND) TopicPhase.Gone else TopicPhase.Failed)
            return
        }
        // The page of a topic has details that are nice to have: a failure to read them leaves the messages as they are.
        val detail = try { client.topicDetail(ref.id) } catch (e: HqUnavailable) { null }
        val messages = strip(view.messages.map(toUi))
        state.update { s ->
            val page = s.topics.page?.takeIf { it.topic.id == ref.id } ?: return@update s
            s.copy(topics = s.topics.copy(page = page.copy(phase = TopicPhase.Ready, detail = detail, messages = messages, older = view.older, newer = view.newer, afterId = TopicPages.anchor(s.messages))))
        }
    }

    private fun pageFailed(ref: TopicRef, phase: TopicPhase) = state.update { s ->
        val page = s.topics.page?.takeIf { it.topic.id == ref.id } ?: return@update s
        s.copy(topics = s.topics.copy(page = page.copy(phase = phase)))
    }

    /** Opens the page again after a failure. */
    fun retryPage() {
        val page = state.value.topics.page ?: return
        state.update { s -> s.copy(topics = s.topics.copy(page = page.copy(phase = TopicPhase.Loading))) }
        scope.launch { loadPage(page.topic, page.focus?.id) }
    }

    /** The newest messages of the open topic, after a reply or a change. A reader who scrolled back into old messages is left where they are. */
    suspend fun refreshPage() {
        val page = state.value.topics.page ?: return
        if (page.phase != TopicPhase.Ready || page.newer != null) return
        val limit = page.messages.size.coerceIn(TOPICS_PAGE, MAX_ITEMS)
        val view = try { client.topicMessages(page.topic.id, limit = limit) } catch (e: HqUnavailable) { return }
        val detail = try { client.topicDetail(page.topic.id) } catch (e: HqUnavailable) { page.detail }
        val messages = strip(view.messages.map(toUi))
        state.update { s ->
            val now = s.topics.page?.takeIf { it.topic.id == page.topic.id } ?: return@update s
            s.copy(topics = s.topics.copy(page = now.copy(messages = messages, detail = detail, older = view.older, newer = null, afterId = TopicPages.anchor(s.messages))))
        }
    }

    fun pageOlder() {
        val page = state.value.topics.page ?: return
        val cursor = page.older ?: return
        if (page.paging) return
        state.update { s -> s.copy(topics = s.topics.copy(page = s.topics.page?.copy(paging = true))) }
        scope.launch {
            val view = try { client.topicMessages(page.topic.id, before = cursor) } catch (e: HqUnavailable) {
                state.update { s -> s.copy(topics = s.topics.copy(page = s.topics.page?.copy(paging = false))) }
                return@launch
            }
            val older = strip(view.messages.map(toUi))
            state.update { s ->
                val now = s.topics.page?.takeIf { it.topic.id == page.topic.id } ?: return@update s
                s.copy(topics = s.topics.copy(page = now.copy(messages = older.filter { m -> now.messages.none { x -> x.id == m.id } } + now.messages, older = view.older, paging = false)))
            }
        }
    }

    fun pageNewer() {
        val page = state.value.topics.page ?: return
        val cursor = page.newer ?: return
        if (page.paging) return
        state.update { s -> s.copy(topics = s.topics.copy(page = s.topics.page?.copy(paging = true))) }
        scope.launch {
            val view = try { client.topicMessages(page.topic.id, after = cursor) } catch (e: HqUnavailable) {
                state.update { s -> s.copy(topics = s.topics.copy(page = s.topics.page?.copy(paging = false))) }
                return@launch
            }
            val newer = strip(view.messages.map(toUi))
            state.update { s ->
                val now = s.topics.page?.takeIf { it.topic.id == page.topic.id } ?: return@update s
                s.copy(topics = s.topics.copy(page = now.copy(messages = now.messages + newer.filter { m -> now.messages.none { x -> x.id == m.id } }, newer = view.newer, paging = false)))
            }
        }
    }

    private companion object {
        const val MAX_ITEMS = 200
        const val HTTP_NOT_FOUND = 404
    }
}
