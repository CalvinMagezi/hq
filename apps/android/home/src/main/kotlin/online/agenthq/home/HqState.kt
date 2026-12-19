package online.agenthq.home

import org.json.JSONArray
import org.json.JSONObject

internal const val TEN_MINUTES_MS = 10 * 60 * 1000L

internal enum class AgentState(val wireValue: String) {
    WORKING("working"),
    IDLE("idle"),
    WAITING("waiting"),
}

internal data class HqAgent(val state: AgentState, val name: String?, val taskTitle: String?)

internal data class HqState(
    val approvals: Int,
    val agents: List<HqAgent>,
    val updatedAt: Long,
    val activeTaskTitle: String? = null,
    val newestApprovalTitle: String? = null,
    val tasksRunning: Int = 0,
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
                    approvals,
                    parseAgents(encoded.getJSONArray("agents")),
                    updatedAt,
                    tasks?.optionalTitle("activeTitle"),
                    encoded.optionalTitle("newestApproval"),
                    (tasks?.opt("running") as? Int)?.coerceAtLeast(0) ?: 0,
                ).takeUnless { it.isStale(now) }
            }.getOrNull()
        }

        private fun parseAgents(agents: JSONArray): List<HqAgent> = List(agents.length()) { index ->
            val agent = agents.getJSONObject(index)
            val state = agent.getString("state")
            HqAgent(
                AgentState.entries.first { it.wireValue == state },
                agent.optionalTitle("name"),
                agent.optionalTitle("task"),
            )
        }

        private fun JSONObject.optionalTitle(key: String): String? =
            (opt(key) as? String)?.takeIf(String::isNotBlank)
    }
}
