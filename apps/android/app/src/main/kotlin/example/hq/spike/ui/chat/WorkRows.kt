package example.hq.spike.ui.chat

import example.hq.spike.data.TopicItem
import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkKind
import example.hq.spike.ui.chat.blocks.Plain

/** One thing in the conversation: a message as a bubble, or a run of one helper's lines folded into a single row. */
sealed interface ChatItem {
    /** Stable for the item's life, so the list keeps its place when the item changes. */
    val key: String

    data class Bubble(val message: UiMessage) : ChatItem {
        override val key: String get() = message.id
    }

    /** [groupKey] is the session, else the task, the lines are about; [sessionId] is set when it is a session. */
    data class Work(val id: String, val groupKey: String, val sessionId: String?, val messages: List<UiMessage>) : ChatItem {
        override val key: String get() = "work:$id"
    }

    /** A card, marker, tag header or group of the topics view (docs/TOPICS_CONTRACT.md section 3); its key is the server's `item_id`. */
    data class Topic(val item: TopicItem) : ChatItem {
        override val key: String get() = item.itemId
    }

    /** "Today", "Monday": above the first card or group of a day. [at] is the time of the item it sits above. */
    data class Day(override val key: String, val at: String) : ChatItem

    /** "Away 1 h 04 min. Folded into 3 topics." with Undo, right under the newest card folded while the owner was away. */
    data class Fold(val folds: AwayFolds) : ChatItem {
        override val key: String get() = "fold"
    }
}

/** What a row shows of its helper. */
data class WorkInfo(val name: String?, val running: Boolean)

/**
 * One live row per piece of work. A session driver posts "Sent to ...", "Left ... working" and "finished a turn" lines, and each used to
 * take a bubble. A run of such lines about the same session (else task) is one row. Grouping reads `meta.work`
 * (docs/TOPICS_CONTRACT.md section 1) and, on rows written before the stamp, `meta.driver` and `meta.notice`. No model is involved.
 */
object WorkRows {
    /** The kinds that fold into a row. A reply, a finished task and anything unknown stay bubbles: the owner reads those. */
    private val FOLDS = setOf(WorkKind.DriverUpdate, WorkKind.DriveOn, WorkKind.CoderResult, WorkKind.Side)
    private const val LATEST_MAX = 90

    class Member(val key: String, val kind: WorkKind, val sessionId: String?)

    /** Which row a message belongs to, or null when it stays a bubble. */
    fun memberOf(m: UiMessage): Member? {
        // Something the owner wrote, or that asks the owner a question, is never folded away.
        if (m.speaker == Speaker.User || m.offer != null || m.quickReplies.isNotEmpty() || m.sending || m.queued) return null
        val stamp = m.work.work
        if (stamp != null) {
            val key = stamp.sessionId ?: stamp.taskId
            return if (key != null && stamp.kind in FOLDS) Member(key, stamp.kind, stamp.sessionId) else null
        }
        val notice = m.work.notice
        if (notice?.kind == "drive_on" && notice.subject != null) return Member(notice.subject, WorkKind.DriveOn, notice.subject)
        // Before the stamp: a driver post with no tool steps is an update; with steps it was HQ answering a turn.
        val session = m.work.driverSession
        if (session != null && m.tools.isEmpty()) return Member(session, WorkKind.DriverUpdate, session)
        return null
    }

    /**
     * The chat as bubbles and work rows, oldest first. "HQ started driving" is said once per session: a later copy is left out,
     * so chats that repeated it read clean. A run continues across a page join because the list is built from every loaded message.
     */
    fun build(messages: List<UiMessage>): List<ChatItem> {
        val out = mutableListOf<ChatItem>()
        val droveOn = mutableSetOf<String>()
        for (message in messages) {
            val member = memberOf(message)
            if (member == null) {
                out += ChatItem.Bubble(message)
                continue
            }
            if (member.kind == WorkKind.DriveOn && !droveOn.add(member.key)) continue
            val last = out.lastOrNull()
            if (last is ChatItem.Work && last.groupKey == member.key) out[out.lastIndex] = last.copy(messages = last.messages + message)
            else out += ChatItem.Work(message.id, member.key, member.sessionId, listOf(message))
        }
        return out
    }

    /** Updates a row stands for: the drive-on line is the row's start, not an update. */
    fun updateCount(messages: List<UiMessage>): Int = messages.count { memberOf(it)?.kind != WorkKind.DriveOn }.takeIf { it > 0 } ?: messages.size

    /** The latest line of a row as one short plain sentence. */
    fun latestLine(messages: List<UiMessage>, max: Int = LATEST_MAX): String {
        val m = messages.lastOrNull { memberOf(it)?.kind != WorkKind.DriveOn } ?: messages.lastOrNull() ?: return ""
        val first = m.text.lineSequence().firstOrNull { it.isNotBlank() }.orEmpty()
        val plain = Plain.strip(first).replace(Regex("\\s+"), " ").trim().trimEnd('.')
        return if (plain.length > max) plain.take(max - 1).trimEnd() + "…" else plain
    }

    /** What a row shows of its helper, from the sessions the chat watches. A helper HQ cannot find is not drawn as running. */
    fun info(sessions: List<WatchedSession>, sessionId: String?): WorkInfo {
        val s = sessionId?.let { id -> sessions.firstOrNull { it.id == id } } ?: return WorkInfo(null, false)
        return WorkInfo((s.label.ifBlank { s.harness }).ifBlank { null }, s.running && s.agentStatus != "done")
    }

    /** The row that holds message [id], or the bubble of it, so a jump to a message lands on what shows it. */
    fun indexOfMessage(items: List<ChatItem>, id: String): Int = items.indexOfFirst { item ->
        when (item) {
            is ChatItem.Bubble -> item.message.id == id
            is ChatItem.Work -> item.messages.any { it.id == id }
            is ChatItem.Topic -> TopicItems.stands(item.item, id)
            is ChatItem.Day, is ChatItem.Fold -> false
        }
    }
}
