package example.hq.spike.ui.chat

import example.hq.spike.data.HqClient
import example.hq.spike.data.TopicsConfig
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** What the phone asks HQ for the Topics screen, against a small HQ of its own. */
class TopicChatsTest {
    private val asked = CopyOnWriteArrayList<String>()
    private lateinit var server: ServerSocket
    private var list = """{"topics":[{"id":"a","tag":"a","name":"A","chat":{"thread_id":"th-a","unread":true}},{"id":"b","tag":"b","name":"B"}],"chats":true}"""
    private val state = MutableStateFlow(ChatUiState(topics = TopicsUi(config = TopicsConfig(2, true, 60, 7))))

    private fun answer(path: String): String = when {
        path.startsWith("/api/threads/search") -> """{"partial":true,"messages":[{"message_id":"m1","thread_id":"th-a","topic":{"id":"a","tag":"a","name":"A"}},{"message_id":"m2","thread_id":"main"}]}"""
        "has_chat=1" in path -> """{"topics":[{"id":"a","tag":"a","name":"A","chat":{"thread_id":"th-a"}}]}"""
        else -> list
    }

    @Before fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) try {
                server.accept().use { socket ->
                    val input = socket.getInputStream().bufferedReader()
                    val path = input.readLine().orEmpty().split(' ').getOrNull(1) ?: return@use
                    while (input.readLine().orEmpty().isNotEmpty()) Unit
                    asked += path
                    val bytes = answer(path).toByteArray()
                    socket.getOutputStream().apply {
                        write("HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                        write(bytes)
                        flush()
                    }
                }
            } catch (e: java.io.IOException) {
                // The test is over and closed the server.
            }
        }.start()
    }

    @After fun stop() = server.close()

    private val chats by lazy { TopicChats(HqClient({ "t" }, "http://127.0.0.1:${server.localPort}"), state, CoroutineScope(Dispatchers.IO)) }

    private fun until(done: (TopicsUi) -> Boolean): TopicsUi = runBlocking { withTimeout(10_000) { state.first { done(it.topics) }.topics } }

    @Test fun oneReadBringsTheListAndTheChats() {
        chats.refresh()
        val ui = until { it.list.topics != null }
        assertEquals(listOf("a", "b"), ui.list.topics?.map { it.id })
        assertEquals(listOf("a"), ui.chats.map { it.id })
        assertEquals(1, TopicListRules.unreadCount(ui))
        assertEquals("no second read for the chats", 1, asked.size)
    }

    @Test fun anOlderHqIsAskedForTheChatsToo() {
        list = """{"topics":[{"id":"a","tag":"a","name":"A"}]}"""
        chats.refresh()
        assertEquals("th-a", until { it.chats.isNotEmpty() }.chats.single().chat?.threadId)
        assertEquals(2, asked.size)
    }

    @Test fun aSearchAsksOnceTypingStopsAndKeepsOnlyWhatBelongsToATopic() {
        chats.search("fe")
        chats.search("fence")
        val said = until { it.said.query == "fence" && !it.said.working }.said
        assertEquals(listOf("m1"), said.hits.map { it.messageId })
        assertTrue(said.partial)
        assertEquals(1, asked.size)
        assertTrue(asked.single(), "in_topics=1" in asked.single())
        chats.search("f")
        assertTrue("one letter is not looked for", state.value.topics.said.hits.isEmpty())
    }

    @Test fun aThreadIsATopicsOnlyWhenHqSaysSo() = runBlocking {
        assertEquals("a", chats.topicOf("th-a")?.id)
        assertNull(chats.topicOf("some-other-chat"))
    }
}
