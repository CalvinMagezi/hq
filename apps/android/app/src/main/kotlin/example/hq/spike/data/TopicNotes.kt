package example.hq.spike.data

import org.json.JSONObject

/*
 * Notes and folders on a topic (docs/TOPICS_CONTRACT.md section 10, Vault V3). Read defensively like the rest of the topic wire: a field this app does not know is skipped,
 * and a server without them sends none, which reads as a topic with no notes.
 */

/** How a note is in a topic: a task of the topic links it, it sits in a folder bound to the topic, or the owner added it. */
enum class NoteSource(val code: String) {
    Task("task"), Folder("folder"), Owner("owner");

    companion object {
        fun of(code: String?): NoteSource = entries.firstOrNull { it.code == code } ?: Folder
    }
}

data class TopicNote(val path: String, val title: String, val mtime: String, val source: NoteSource)

/** A page of a topic's notes. [partial] is true while HQ's note index has not finished its first pass: show what is there and ask again later. */
data class TopicNotes(val items: List<TopicNote>, val total: Int, val partial: Boolean)

object TopicNotesWire {
    fun note(o: JSONObject): TopicNote? {
        val path = o.optString("path", "").ifBlank { return null }
        return TopicNote(path, o.optString("title", ""), o.optString("mtime", ""), NoteSource.of(o.optString("source", "")))
    }

    fun notes(o: JSONObject?): TopicNotes? {
        if (o == null) return null
        val items = o.optJSONArray("items").objectsLenient().mapNotNull(::note)
        return TopicNotes(items, o.optInt("total", items.size), o.optBoolean("partial", false))
    }

    fun page(body: String): TopicNotes = notes(JSONObject(body)) ?: TopicNotes(emptyList(), 0, false)

    /** The `topics` of a note or a folder; null when the key is absent (Topics is off, or an HQ without them), which is not the same as an empty list. */
    fun topicsOf(o: JSONObject): List<TopicRef>? = if (o.optJSONArray("topics") == null) null else TopicRef.listFrom(o.optJSONArray("topics"))
}

/** A pin HQ loads into every chat, as `hqReads[]` of `GET /api/pinned` lists it. [listed] is false for a pin in HQ's own folders that the notes list does not carry. */
data class PinRead(val path: String, val title: String, val listed: Boolean)

/** What `GET /api/pinned` says: the pins, which of them HQ reads, and the most it ever reads. An older HQ sends no marks, so [reads] is empty and [cap] 0. */
data class PinnedReport(val notes: List<HqClient.NoteItem>, val reads: List<PinRead>, val cap: Int)

internal object PinnedWire {
    fun report(body: String): PinnedReport {
        val o = JSONObject(body)
        return PinnedReport(
            o.optJSONArray("notes").objects().map(NoteWire::item),
            o.optJSONArray("hqReads").objectsLenient().mapNotNull { r ->
                val path = r.optString("path", "").ifBlank { return@mapNotNull null }
                PinRead(path, r.optString("title", ""), r.optBoolean("listed", true))
            },
            o.optInt("hqReadsCap", 0),
        )
    }
}
