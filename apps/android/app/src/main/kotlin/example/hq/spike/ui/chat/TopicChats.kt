package example.hq.spike.ui.chat

import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicRef
import example.hq.spike.data.listTopics
import example.hq.spike.data.openTopicChat
import example.hq.spike.data.topicChats
import example.hq.spike.data.topicDetail
import kotlinx.coroutines.CoroutineScope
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

    /** Reads both lists again. Events arrive in bursts: one read at a time, and one more when something came meanwhile. */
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
                val chats = if (!state.value.topics.hasChats) null else try { client.topicChats() } catch (e: HqUnavailable) { null }
                val all = try { client.listTopics(limit = LIST_LIMIT) } catch (e: HqUnavailable) { null }
                // What is already on screen stays when HQ does not answer; only a list never read says it failed.
                state.update { s ->
                    val list = if (all != null) TopicList(all) else s.topics.list.copy(failed = s.topics.list.topics == null)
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

    private companion object {
        const val LIST_LIMIT = 100
    }
}
