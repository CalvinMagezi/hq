package online.agenthq.home

import org.json.JSONArray
import org.json.JSONObject

internal const val TEN_MINUTES_MS = 10 * 60 * 1000L

internal enum class AgentState(val wireValue: String) {
    WORKING("working"),
    IDLE("idle"),
    WAITING("waiting"),
}

internal data class HqState(val approvals: Int, val agents: List<AgentState>, val updatedAt: Long) {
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
                HqState(approvals, parseAgents(encoded.getJSONArray("agents")), updatedAt)
                    .takeUnless { it.isStale(now) }
            }.getOrNull()
        }

        private fun parseAgents(agents: JSONArray): List<AgentState> = List(agents.length()) { index ->
            val state = agents.getJSONObject(index).getString("state")
            AgentState.entries.first { it.wireValue == state }
        }
    }
}
