package online.agenthq.home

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

internal data class HqApproval(val id: String, val helper: String, val summary: String)
internal data class HqAskChoice(val id: String, val label: String)
internal data class HqAsk(val id: String, val title: String, val questionId: String?, val options: List<HqAskChoice>)
internal data class HqRecentNote(val path: String, val title: String, val folder: String, val modifiedAtMs: Long)
internal data class HqCalendarEvent(val startMs: Long, val endMs: Long, val allDay: Boolean, val title: String)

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
) {
    fun isStale(now: Long): Boolean = updatedAt < now - TEN_MINUTES_MS

    companion object {
        fun parse(json: String?, now: Long): HqState? {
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
                ).takeUnless { it.isStale(now) }
            }.getOrNull()
        }

        private fun parseAgents(agents: JSONArray): List<HqAgent> = List(agents.length()) { index ->
            val agent = agents.getJSONObject(index)
            val state = agent.getString("state")
            HqAgent(
                AgentState.entries.first { it.wireValue == state },
                agent.optionalText("name"),
                agent.optionalText("task"),
                agent.optionalText("id"),
                agent.optionalText("lane"),
                agent.optionalText("quota"),
            )
        }

        private fun parseApprovalItems(array: JSONArray?): List<HqApproval> = array.objects().mapNotNull {
            val id = it.optString("id").ifBlank { return@mapNotNull null }
            HqApproval(id, it.optString("helper"), it.optString("summary"))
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
