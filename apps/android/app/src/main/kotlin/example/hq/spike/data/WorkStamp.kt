package example.hq.spike.data

import org.json.JSONObject

/** The kinds `meta.work.kind` can carry (docs/TOPICS_CONTRACT.md section 1). A kind this app does not know reads as [Other]. */
enum class WorkKind(val wire: String) {
    DriverUpdate("driver_update"), DriverReply("driver_reply"), DriveOn("drive_on"), TaskDone("task_done"), CoderResult("coder_result"), Side("side"), Other("other");

    companion object {
        fun of(wire: String?): WorkKind = entries.firstOrNull { it.wire == wire && it != Other } ?: Other
    }
}

/** What a message says about the piece of work that wrote it (`meta.work`). At least one id is set. */
data class WorkStamp(val sessionId: String?, val taskId: String?, val initiativeId: String?, val kind: WorkKind) {
    companion object {
        /** The stamp of `meta.work`, or null when it names no session, task or initiative. Anything off the contract is dropped, never an error. */
        fun from(o: JSONObject?): WorkStamp? {
            if (o == null) return null
            val session = o.text("session_id")
            val task = o.text("task_id")
            val initiative = o.text("initiative_id")
            if (session == null && task == null && initiative == null) return null
            return WorkStamp(session, task, initiative, WorkKind.of(o.text("kind")))
        }
    }
}

/** An owner-facing line (`meta.notice`): it never reaches the model and carries no footers. */
data class NoticeMeta(val kind: String, val subject: String?, val displayId: String?) {
    companion object {
        fun from(o: JSONObject?): NoticeMeta? {
            val kind = o?.text("kind") ?: return null
            return NoticeMeta(kind, o.text("subject"), o.text("display_id"))
        }
    }
}

/**
 * What a reply changed (`meta.changed_notes`): how many notes, how many topic moves and Needs-you clears besides ([items]), and the
 * owner's message the one Undo is asked about. With any [items] the line speaks of changes, not notes.
 */
data class ChangedNotes(val turn: String, val count: Int, val items: Int = 0) {
    companion object {
        /** Null unless it names a turn and at least one change, so a bad row shows no line. */
        fun from(o: JSONObject?): ChangedNotes? {
            val turn = o?.text("turn") ?: return null
            val count = o.optInt("count", 0).coerceAtLeast(0)
            val items = o.optInt("items", 0).coerceAtLeast(0)
            return if (count + items >= 1) ChangedNotes(turn, count, items) else null
        }
    }
}

/**
 * What the grouping reads from a message's `meta` besides its words: the work stamp, the notice mark, and the session of
 * a driver post (`meta.driver.session_id`) for rows written before the stamp existed.
 */
data class WorkMeta(
    val work: WorkStamp? = null, val notice: NoticeMeta? = null, val driverSession: String? = null,
    /** HQ's offer to fold messages into a topic (`meta.fold_offer`). */
    val foldOffer: FoldOffer? = null,
    /** The topics a reply drew on (`meta.from_topics`); anything that is not a topic reference is dropped. */
    val fromTopics: List<TopicRef> = emptyList(),
    /** The notes HQ changed while answering (`meta.changed_notes`), with the one Undo. */
    val changedNotes: ChangedNotes? = null,
    /** Work this reply passed to a topic or offers to (`meta.topic_cards`), each at its place in HQ's list. */
    val topicCards: List<TopicCard?> = emptyList(),
    /** The topic this line reports on (`meta.topic_rollup`): work passed there has ended or waits. */
    val reportsOn: TopicRef? = null,
    /** The owner's message this reply answered (`meta.turn`): what the "HQ saved" line asks about. */
    val turn: String? = null,
) {
    companion object {
        fun from(meta: JSONObject?): WorkMeta {
            if (meta == null) return WorkMeta()
            fun rollup(o: JSONObject?) = o?.text("topic_id")?.let { TopicRef(it, o.text("tag").orEmpty(), o.text("name") ?: return@let null) }
            return WorkMeta(WorkStamp.from(meta.optJSONObject("work")), NoticeMeta.from(meta.optJSONObject("notice")), meta.optJSONObject("driver")?.text("session_id"), FoldOffer.from(meta.optJSONObject("fold_offer")), TopicRef.listFrom(meta.optJSONArray("from_topics")), ChangedNotes.from(meta.optJSONObject("changed_notes")), topicCards = TopicCard.listFrom(meta.optJSONArray("topic_cards")), reportsOn = rollup(meta.optJSONObject("topic_rollup")), turn = meta.text("turn"))
        }
    }
}

private fun JSONObject.text(key: String): String? = optString(key, "").trim().ifEmpty { null }
