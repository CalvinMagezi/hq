package example.hq.spike.data

import java.net.URLEncoder
import org.json.JSONObject

// Who wrote each version of a note, and putting back the text HQ's last change replaced.

/** One recorded version of a note, as `GET /api/note/versions` lists it, newest first. */
data class NoteVersion(
    val id: Long,
    val isCurrent: Boolean,
    /** The helper or agent that wrote it, when HQ knows. */
    val actor: String?,
    val sourceKind: String,
    val writtenAt: String,
    val unattributed: Boolean,
    val reviewState: String,
    val reviewReason: String?,
)

object NoteHistoryWire {
    fun versions(o: JSONObject): List<NoteVersion> {
        val rows = o.optJSONArray("versions") ?: return emptyList()
        return (0 until rows.length()).mapNotNull { rows.optJSONObject(it) }.map { v ->
            NoteVersion(
                id = v.optLong("id"),
                isCurrent = v.optBoolean("is_current", false),
                actor = NoteWire.text(v, "actor"),
                sourceKind = v.optString("source_kind", ""),
                writtenAt = v.optString("written_at", ""),
                unattributed = v.optBoolean("unattributed", false),
                reviewState = v.optString("review_state", ""),
                reviewReason = NoteWire.text(v, "review_reason"),
            )
        }
    }
}

private fun encoded(path: String) = URLEncoder.encode(path, "UTF-8")

/** Every recorded version of the note, newest first. */
suspend fun HqClient.noteVersions(path: String): List<NoteVersion> =
    send(authed("/api/note/versions?path=${encoded(path)}").build()) { NoteHistoryWire.versions(JSONObject(it)) }

/** The text the note had before HQ's change [id], or null when HQ did not keep it. */
suspend fun HqClient.noteBefore(path: String, id: Long): String? = try {
    send(authed("/api/note/version?path=${encoded(path)}&id=$id").build()) { JSONObject(it).optString("content", "") }
} catch (e: HqUnavailable) {
    if (e.status != HqClient.HTTP_NOT_FOUND) throw e
    null
}

/** Writes back the text HQ's change [id] replaced. False when the note changed since, so nothing was written. */
suspend fun HqClient.putBackNote(path: String, id: Long): Boolean = try {
    send(authed("/api/note/restore-version").post(json(JSONObject().put("path", path).put("id", id))).build()) { }
    true
} catch (e: HqUnavailable) {
    // 409 is a newer edit; 404 is a kept text that is gone. Either way the note was left as it is.
    if (e.status != HTTP_CONFLICT && e.status != HqClient.HTTP_NOT_FOUND) throw e
    false
}

private const val HTTP_CONFLICT = 409
