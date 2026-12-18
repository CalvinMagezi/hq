package example.hq.spike.home

import org.json.JSONArray
import org.json.JSONObject

/** What the HQ home screen may know. It carries names and counts the owner already sees in the app, never usage or notification text. */
data class HqState(
    val bridge: Bridge = Bridge.Unpaired,
    val agents: List<AgentFact> = emptyList(),
    val approvals: Int = 0,
    val newestApproval: String? = null,
    val tasksRunning: Int = 0,
    val activeTitle: String? = null,
    val updatedAtMs: Long = 0L,
) {
    enum class Bridge { Unpaired, Offline, Linked }
    enum class Scene { Busy, Calm, Private, Climbing, Syncing }

    data class AgentFact(val id: String, val name: String, val lane: String, val state: String, val task: String?)

    /** Chosen on the device from the facts above; the Private scene is for a mode the owner picks, never derived. */
    fun scene(): Scene = when {
        bridge != Bridge.Linked -> Scene.Syncing
        agents.any { it.state == STATE_WORKING } -> Scene.Busy
        tasksRunning > 0 -> Scene.Climbing
        else -> Scene.Calm
    }

    fun toJson(): String = JSONObject().apply {
        put("v", VERSION)
        put("bridge", bridge.name.lowercase())
        put("agents", JSONArray(agents.map { a ->
            JSONObject().put("id", a.id).put("name", a.name).put("lane", a.lane).put("state", a.state).put("task", a.task ?: JSONObject.NULL)
        }))
        put("approvals", approvals)
        put("newestApproval", newestApproval ?: JSONObject.NULL)
        put("tasks", JSONObject().put("running", tasksRunning).put("activeTitle", activeTitle ?: JSONObject.NULL))
        put("scene", scene().name.lowercase())
        put("updatedAt", updatedAtMs)
    }.toString()

    companion object {
        const val VERSION = 1
        const val STATE_WORKING = "working"
        const val STATE_IDLE = "idle"
        const val STATE_WAITING = "waiting"

        fun fromJson(text: String): HqState = try {
            val o = JSONObject(text)
            val agents = o.optJSONArray("agents") ?: JSONArray()
            val tasks = o.optJSONObject("tasks") ?: JSONObject()
            HqState(
                bridge = Bridge.entries.firstOrNull { it.name.equals(o.optString("bridge"), true) } ?: Bridge.Unpaired,
                agents = (0 until agents.length()).map { i -> agents.getJSONObject(i) }.map {
                    AgentFact(it.optString("id"), it.optString("name"), it.optString("lane"), it.optString("state"), it.optStringOrNull("task"))
                },
                approvals = o.optInt("approvals"),
                newestApproval = o.optStringOrNull("newestApproval"),
                tasksRunning = tasks.optInt("running"),
                activeTitle = tasks.optStringOrNull("activeTitle"),
                updatedAtMs = o.optLong("updatedAt"),
            )
        } catch (e: org.json.JSONException) {
            HqState()
        }

        private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else optString(key).ifBlank { null }

        /** Maps a helper row's agent status to the three states the launcher draws. */
        fun agentState(agentStatus: String): String = when (agentStatus) {
            "working" -> STATE_WORKING
            "blocked" -> STATE_WAITING
            else -> STATE_IDLE
        }
    }
}
