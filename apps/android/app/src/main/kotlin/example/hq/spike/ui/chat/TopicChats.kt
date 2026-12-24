package example.hq.spike.ui.chat

import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicRef
import example.hq.spike.data.openTopicChat
import example.hq.spike.data.searchMessages
import example.hq.spike.data.topicChats
import example.hq.spike.data.topicDetail
import example.hq.spike.data.topicSet
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * The topics as a set: the list the Topics screen shows, which topics have a chat, and a chat's thread made on first use.
 * Opening one is the chat view model's job: a topic chat is an ordinary thread on the same screen as the main one.
 */
class TopicChats(private val client: HqClient, private val state: MutableStateFlow<ChatUiState>, private val scope: CoroutineScope) {
    private var reading = false
    private var again = false
    private var search: Job? = null

    /** Reads the topics again, each with its chat; an older HQ sends the chats on a list of their own. Events arrive in bursts: one read at a time, and one more when something came meanwhile. */
    fun refresh() {
        if (!state.value.topics.on) return
        if (reading) {
            again = true
            return
        }
        reading = true
        scope.launch {
            do {
                again = false
                val all = try { client.topicSet(LIST_LIMIT) } catch (e: HqUnavailable) { null }
                val chats = when {
                    !state.value.topics.hasChats -> null
                    all?.withChats == true -> all.topics.filter { it.chat != null }
                    else -> try { client.topicChats() } catch (e: HqUnavailable) { null }
                }
                // What is already on screen stays when HQ does not answer; only a list never read says it failed.
                state.update { s ->
                    val list = if (all != null) TopicList(all.topics) else s.topics.list.copy(failed = s.topics.list.topics == null)
                    s.copy(topics = s.topics.copy(chats = chats ?: s.topics.chats, list = list))
                }
            } while (again)
            reading = false
        }
    }

    /** Where the topic stands and how much was said about it, for the top of its chat. The chat works without it. */
    fun readDetail(ref: TopicRef) {
        scope.launch {
            val detail = try { client.topicDetail(ref.id) } catch (e: HqUnavailable) { null } ?: return@launch
            state.update { if (it.topics.chat?.id == ref.id) it.copy(topics = it.topics.copy(chatDetail = detail)) else it }
        }
    }

    /** The thread of a topic's chat, or null when HQ did not answer. */
    suspend fun threadOf(topicId: String): String? =
        state.value.topics.chats.firstOrNull { it.id == topicId }?.chat?.threadId
            ?: try { client.openTopicChat(topicId) } catch (e: HqUnavailable) { null } catch (e: org.json.JSONException) { null }

    /** The topic whose own chat is [threadId]; null for any other thread, and when HQ did not answer. */
    suspend fun topicOf(threadId: String): TopicRef? {
        if (!state.value.topics.hasChats) return null
        fun among(topics: List<example.hq.spike.data.Topic>): TopicRef? = topics.firstOrNull { it.chat?.threadId == threadId }?.ref
        return among(state.value.topics.chats) ?: among(try { client.topicChats() } catch (e: HqUnavailable) { emptyList() })
    }

    /** The words typed on the Topics screen, looked for in what was said inside topics, once typing pauses. */
    fun search(typed: String) {
        val words = typed.trim()
        if (words == state.value.topics.said.query && !state.value.topics.said.failed) return
        search?.cancel()
        if (words.length < MIN_CHARS) return said { TopicSaid(words) }
        said { it.copy(query = words, working = true, failed = false) }
        search = scope.launch {
            delay(TYPING_PAUSE_MS)
            val found = try { client.searchMessages(words, inTopics = true) } catch (e: HqUnavailable) { null }
            // An HQ that does not know the question answers with loose messages too: those belong to no row here.
            said { if (found == null) TopicSaid(words, failed = true) else TopicSaid(words, found.hits.filter { h -> h.topic != null }, partial = found.partial) }
        }
    }

    private fun said(change: (TopicSaid) -> TopicSaid) = state.update { it.copy(topics = it.topics.copy(said = change(it.topics.said))) }

    private companion object {
        const val LIST_LIMIT = 100
        const val MIN_CHARS = 2
        const val TYPING_PAUSE_MS = 250L
    }
}
