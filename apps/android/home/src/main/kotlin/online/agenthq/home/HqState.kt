package online.agenthq.home

import java.time.Instant
import java.time.ZoneId
import java.time.ZoneOffset
import org.json.JSONArray
import org.json.JSONObject

internal const val TEN_MINUTES_MS = 10 * 60 * 1000L

internal enum class AgentState(val wireValue: String) {
    WORKING("working"),
    IDLE("idle"),
    WAITING("waiting"),
}

internal data class HqAgent(
    val state: AgentState,
    val name: String?,
    val taskTitle: String?,
    val id: String? = null,
    val harness: String? = null,
    val quota: String? = null,
)

/** [reach] is what HQ said this launcher card may offer: `allow`, `decline` or `open`. Null is an older HQ or a request HQ does not judge, which keeps Approve and Deny. */
internal data class HqApproval(val id: String, val helper: String, val summary: String, val reach: String? = null)
internal data class HqAskChoice(val id: String, val label: String)
internal data class HqAsk(val id: String, val title: String, val questionId: String?, val options: List<HqAskChoice>)
internal data class HqRecentNote(val path: String, val title: String, val folder: String, val modifiedAtMs: Long)
internal data class HqCalendarEvent(val startMs: Long, val endMs: Long, val allDay: Boolean, val title: String) {
    /** Whether it is behind the owner: home neither lists nor finds an event that has ended. */
    fun over(nowMs: Long, zone: ZoneId = ZoneId.systemDefault()): Boolean {
        fun utcDate(ms: Long) = Instant.ofEpochMilli(ms).atZone(ZoneOffset.UTC).toLocalDate()
        // An all-day event ends at midnight UTC after its last date, which east of Greenwich is hours into the next day here.
        if (allDay && utcDate(endMs) > utcDate(startMs)) return utcDate(endMs) <= Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
        return maxOf(startMs, endMs) <= nowMs
    }
}

internal data class HqState(
    val approvals: Int,
    val agents: List<HqAgent>,
    val updatedAt: Long,
    val activeTaskTitle: String? = null,
    val newestApprovalTitle: String? = null,
    val tasksRunning: Int = 0,
    val approvalItems: List<HqApproval> = emptyList(),
    val approvalErrorAt: Long = 0L,
    val recentNotes: List<HqRecentNote> = emptyList(),
    val calendarEvents: List<HqCalendarEvent> = emptyList(),
    val askItems: List<HqAsk> = emptyList(),
    /** HQ's own app said it could not reach HQ when it wrote this. */
    val offline: Boolean = false,
    /** HQ is doing something on this phone right now. */
    val acting: Boolean = false,
    /** The phone's mode as HQ set it: normal, meeting, focus, night or driving. */
    val phoneMode: String = "normal",
) {
    fun isStale(now: Long): Boolean = updatedAt < now - TEN_MINUTES_MS

    fun isLive(now: Long): Boolean = !offline && !isStale(now)

    val hasFacts: Boolean get() = approvals > 0 || agents.isNotEmpty() || recentNotes.isNotEmpty() || calendarEvents.isNotEmpty()

    companion object {
        fun parse(json: String?): HqState? {
            if (json == null) return null
            return runCatching {
                val encoded = JSONObject(json)
                require(encoded.get("v") == 1)
                val approvals = encoded.get("approvals") as Int
                val timestamp = encoded.get("updatedAt")
                require(timestamp is Int || timestamp is Long)
                val updatedAt = (timestamp as Number).toLong()
                require(approvals >= 0 && updatedAt > 0)
                val tasks = encoded.optJSONObject("tasks")
                HqState(
                    approvals = approvals,
                    agents = parseAgents(encoded.getJSONArray("agents")),
                    updatedAt = updatedAt,
                    activeTaskTitle = tasks?.optionalText("activeTitle"),
                    newestApprovalTitle = encoded.optionalText("newestApproval"),
                    tasksRunning = (tasks?.opt("running") as? Int)?.coerceAtLeast(0) ?: 0,
                    approvalItems = parseApprovalItems(encoded.optJSONArray("approvalItems")),
                    approvalErrorAt = encoded.optLong("approvalErrorAt").coerceAtLeast(0),
                    recentNotes = parseRecentNotes(encoded.optJSONArray("recentNotes")),
                    calendarEvents = parseCalendarEvents(encoded.optJSONArray("calendarEvents")),
                    askItems = parseAskItems(encoded.optJSONArray("askItems")),
                    offline = encoded.optString("bridge") == "offline",
                    acting = encoded.optJSONObject("control")?.optBoolean("acting") == true,
                    phoneMode = encoded.optJSONObject("control")?.optString("mode").orEmpty().ifBlank { "normal" },
                )
            }.getOrNull()
        }

        /** A helper in a state this launcher has no word for is left out: HQ may be newer, and the rest still holds. */
        private fun parseAgents(agents: JSONArray): List<HqAgent> = agents.objects().mapNotNull { agent ->
            val state = AgentState.entries.firstOrNull { it.wireValue == agent.optString("state") } ?: return@mapNotNull null
            HqAgent(
                state,
                agent.optionalText("name"),
                agent.optionalText("task"),
                agent.optionalText("id"),
                agent.optionalText("lane"),
                agent.optionalText("quota"),
            )
        }

        private val REACH_WORDS = setOf("allow", "decline", "open")

        private fun parseApprovalItems(array: JSONArray?): List<HqApproval> = array.objects().mapNotNull {
            val id = it.optString("id").ifBlank { return@mapNotNull null }
            HqApproval(id, it.optString("helper"), it.optString("summary"), it.optionalText("reach")?.takeIf { w -> w in REACH_WORDS })
        }

        private fun parseAskItems(array: JSONArray?): List<HqAsk> = array.objects().mapNotNull {
            val id = it.optString("id").ifBlank { return@mapNotNull null }
            val options = it.optJSONArray("options").objects().mapNotNull { o ->
                HqAskChoice(o.optString("id").ifBlank { return@mapNotNull null }, o.optString("label"))
            }
            HqAsk(id, it.optString("title"), it.optionalText("questionId"), options)
        }

        private fun parseRecentNotes(array: JSONArray?): List<HqRecentNote> = array.objects().mapNotNull {
            val path = it.optString("path").ifBlank { return@mapNotNull null }
            HqRecentNote(path, it.optString("title"), it.optString("folder"), it.optLong("modifiedAtMs"))
        }

        private fun parseCalendarEvents(array: JSONArray?): List<HqCalendarEvent> = array.objects().mapNotNull {
            val start = it.optLong("startMs")
            if (start <= 0L) return@mapNotNull null
            HqCalendarEvent(start, it.optLong("endMs"), it.optBoolean("allDay"), it.optString("title"))
        }

        private fun JSONArray?.objects(): List<JSONObject> =
            if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

        private fun JSONObject.optionalText(key: String): String? =
            (opt(key) as? String)?.takeIf(String::isNotBlank)
    }
}
