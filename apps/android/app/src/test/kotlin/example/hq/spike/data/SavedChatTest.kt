package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class SavedChatTest {
    @get:Rule val folder = TemporaryFolder()

    private val saved by lazy { SavedChat(SavedCopy(folder.root)) }

    private fun message(i: Int, content: String = "message $i", meta: JSONObject? = null) =
        JSONObject().put("message_id", "m$i").put("thread_id", "main").put("role", "user").put("content", content).apply { meta?.let { put("meta", it) } }

    private fun rows(range: IntRange, content: String? = null) = JSONArray(range.map { if (content == null) message(it) else message(it, content) })

    @Test fun keepsTheNewestThirtyOldestFirst() {
        saved.write("main", rows(1..100), atMs = 7)
        val chat = saved.read()!!
        assertEquals("main", chat.threadId)
        assertEquals(7L, chat.atMs)
        assertEquals((71..100).map { "m$it" }, chat.messages.map { it.id })
    }

    @Test fun aChatTooBigToKeepLosesItsOldestFirst() {
        saved.write("main", rows(1..30, content = "x".repeat(20_000)))
        val ids = saved.read()!!.messages.map { it.id }
        assertTrue(ids.size in 1..12)
        assertEquals("m30", ids.last())
    }

    @Test fun whatCouldBeActedOnAndToolPayloadsAreLeftOut() {
        val meta = JSONObject()
            .put("quick_replies", JSONArray(listOf("Yes")))
            .put("tool_steps", JSONArray(listOf(JSONObject().put("id", "t1").put("name", "vault_read").put("args", "{}").put("result", "text"))))
        val original = message(1, meta = meta)
        saved.write("main", JSONArray(listOf(original)))
        val back = saved.read()!!.messages.single()
        assertTrue(back.quickReplies.isEmpty())
        assertEquals("vault_read", back.tools.single().name)
        assertNull(back.tools.single().args)
        assertNull(back.tools.single().result)
        // The caller's own object is not changed.
        assertTrue(original.getJSONObject("meta").has("quick_replies"))
    }

    @Test fun nothingToKeepForgetsTheCopy() {
        saved.write("main", rows(1..2))
        saved.write("main", JSONArray())
        assertNull(saved.read())
    }

    @Test fun theTopicsViewGivesItsMessagesOnly() {
        val view = JSONObject().put(
            "items",
            JSONArray(listOf(JSONObject().put("kind", "message").put("message", message(1)), JSONObject().put("kind", "card"), JSONObject().put("kind", "message").put("message", message(2)))),
        )
        val out = SavedChat.messagesOfView(view.toString())
        assertEquals(2, out.length())
        assertFalse(SavedChat.messagesOfView("not json").length() > 0)
    }
}
