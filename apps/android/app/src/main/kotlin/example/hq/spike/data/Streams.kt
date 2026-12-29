package example.hq.spike.data

import org.json.JSONObject

/** Where a job sent beside a running reply has got to (`docs/WORK_STREAMS.md`). */
enum class StreamStatus {
    Running, Waiting, Done, Failed, Stopped;

    companion object {
        fun from(word: String?): StreamStatus? = entries.firstOrNull { it.name.equals(word, ignoreCase = true) }
    }
}

/**
 * `meta.stream`: a job done beside the main reply in a chat of its own. The owner's message that started it carries it, or HQ's
 * line when HQ split the job off itself ([started]), and so does the answer that comes back.
 */
data class StreamMark(val threadId: String, val title: String, val status: StreamStatus, val started: Boolean = false) {
    companion object {
        /** Anything without a chat and a known status is not a job. */
        fun from(o: JSONObject?): StreamMark? {
            if (o == null) return null
            val thread = o.optString("thread_id").ifEmpty { return null }
            val status = StreamStatus.from(o.optString("status")) ?: return null
            return StreamMark(thread, o.optString("title"), status, o.optBoolean("started"))
        }
    }
}
