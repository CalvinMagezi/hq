package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * The end of the main chat as HQ last sent it, kept on this phone so that after an app update or a restart the chat opens on it instead
 * of on nothing while HQ starts. It is only ever something to look at until HQ answers: what could be acted on (offers, answer buttons,
 * settings cards) and the bulky tool arguments and results are left out.
 */
class SavedChat(private val copy: SavedCopy) {
    data class Chat(val threadId: String, val atMs: Long, val messages: List<StoredMessage>)

    /** [rows] are HQ's own message objects, oldest first. The newest [KEEP] are kept, fewer if they would not fit. */
    fun write(threadId: String, rows: JSONArray, atMs: Long = System.currentTimeMillis()) {
        var keep = (maxOf(0, rows.length() - KEEP) until rows.length()).mapNotNull { i -> rows.optJSONObject(i)?.let(::slim) }
        var body = body(threadId, keep)
        while (keep.isNotEmpty() && body.toString().toByteArray().size > MAX_BYTES) {
            // The oldest go first: the end of the chat is what the owner was reading.
            keep = keep.drop(maxOf(1, keep.size / 4))
            body = body(threadId, keep)
        }
        if (keep.isEmpty()) forget() else copy.write(PLACE, SavedCopy.Source.Phone, body, atMs)
    }

    fun read(): Chat? {
        val saved = copy.read(PLACE) ?: return null
        return try {
            val threadId = saved.body.getString("thread_id")
            val rows = saved.body.getJSONArray("messages")
            Chat(threadId, saved.atMs, (0 until rows.length()).map { StoredMessage.from(rows.getJSONObject(it)) })
        } catch (e: JSONException) {
            forget()
            null
        }
    }

    fun forget() = copy.forget(PLACE)

    private fun body(threadId: String, rows: List<JSONObject>) = JSONObject().put("thread_id", threadId).put("messages", JSONArray(rows))

    private fun slim(message: JSONObject): JSONObject {
        val out = JSONObject(message.toString())
        val meta = out.optJSONObject("meta") ?: return out
        ACTIONABLE.forEach { meta.remove(it) }
        meta.optJSONArray("tool_steps")?.let { steps ->
            for (i in 0 until steps.length()) steps.optJSONObject(i)?.let { it.remove("args"); it.remove("result") }
        }
        return out
    }

    companion object {
        const val KEEP = 30
        private const val PLACE = "main_chat"
        /** Room under the saved copy's own limit for the wrapper it adds. */
        private const val MAX_BYTES = SavedCopy.MAX_PLACE_BYTES - 1024
        private val ACTIONABLE = listOf("offer", "quick_replies", "quick_kind", "settings_cards")

        /** The message objects inside the topics view of a chat (`?view=topics`), in the order shown. */
        fun messagesOfView(body: String): JSONArray {
            val out = JSONArray()
            val items = try { JSONObject(body).optJSONArray("items") } catch (e: JSONException) { null } ?: return out
            for (i in 0 until items.length()) {
                val item = items.optJSONObject(i) ?: continue
                if (item.optString("kind") == "message") item.optJSONObject("message")?.let { out.put(it) }
            }
            return out
        }
    }
}
