package example.hq.spike.ui.chat

import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.listTopics
import example.hq.spike.data.openTopicChat
import example.hq.spike.data.topicChats
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * The topic chats as a set: which ones exist (for the strip), the list of every topic, and a chat's thread made on first use.
 * Opening one is the chat view model's job: a topic chat is an ordinary thread on the same screen as the main one.
 */
class TopicChats(private val client: HqClient, private val state: MutableStateFlow<ChatUiState>, private val scope: CoroutineScope) {
    private var reading = false
    private var again = false

    /** Reads the strip again. Events arrive in bursts: one read at a time, and one more when something came meanwhile. */
    fun refresh() {
        if (!state.value.topics.hasChats) return
        if (reading) {
            again = true
            return
        }
        reading = true
        scope.launch {
            do {
                again = false
                val chats = try { client.topicChats() } catch (e: HqUnavailable) { null }
                if (chats != null) state.update { it.copy(topics = it.topics.copy(chats = chats)) }
            } while (again)
            reading = false
        }
    }

    fun openList() {
        state.update { it.copy(topics = it.topics.copy(all = TopicList())) }
        scope.launch {
            val list = try { TopicList(client.listTopics(limit = LIST_LIMIT)) } catch (e: HqUnavailable) { TopicList(failed = true) }
            state.update { if (it.topics.all == null) it else it.copy(topics = it.topics.copy(all = list)) }
        }
    }

    fun closeList() = state.update { it.copy(topics = it.topics.copy(all = null)) }

    /** The thread of a topic's chat, or null when HQ did not answer. */
    suspend fun threadOf(topicId: String): String? =
        state.value.topics.chats.firstOrNull { it.id == topicId }?.chat?.threadId
            ?: try { client.openTopicChat(topicId) } catch (e: HqUnavailable) { null } catch (e: org.json.JSONException) { null }

    private companion object {
        const val LIST_LIMIT = 100
    }
}
