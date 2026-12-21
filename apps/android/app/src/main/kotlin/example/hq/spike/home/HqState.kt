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
    val control: ControlFacts = ControlFacts(),
    /** Up to three pending permission requests, newest first, for the launcher's Approve and Deny buttons. */
    val approvalItems: List<ApprovalItem> = emptyList(),
    /** When the last permission answer failed, so the launcher can show a short error row; zero once an answer or poll clears it. */
    val approvalErrorAt: Long = 0L,
    /** The four newest vault notes, titles and folders only, never their bodies. */
    val recentNotes: List<RecentNote> = emptyList(),
    /** The next three events today and tomorrow, read on this phone only. */
    val calendarEvents: List<CalendarEvent> = emptyList(),
    /** Up to three open questions HQ asked (`ask_owner`), newest first; a one-tap answer is offered only where the server allowed it. */
    val askItems: List<AskItem> = emptyList(),
) {
    /** [reach] is HQ's word for the launcher card (`allow`, `decline` or `open`); null when HQ does not judge this request, which keeps Approve and Deny. */
    data class ApprovalItem(val id: String, val helper: String, val summary: String, val reach: String? = null)
    /** [questionId] and [options] are set only for a low-risk one-question ask, so the launcher shows buttons only where one tap is safe. */
    data class AskItem(val id: String, val title: String, val questionId: String? = null, val options: List<AskChoice> = emptyList())
    data class AskChoice(val id: String, val label: String)
    data class RecentNote(val path: String, val title: String, val folder: String, val modifiedAtMs: Long = 0L)
    data class CalendarEvent(val startMs: Long, val endMs: Long, val allDay: Boolean, val title: String)
    enum class Bridge { Unpaired, Offline, Linked }
    enum class Scene { Busy, Calm, Private, Climbing, Syncing }

    /**
     * The control ladder as the launcher may see it: which switches are on, whether HQ is acting right now, when the soonest one
     * turns itself off, and whether the owner just pressed Stop. Switches and times only, never what HQ is doing.
     */
    data class ControlFacts(
        val rungs: Set<Int> = emptySet(),
        val acting: Boolean = false,
        val actingRung: Int? = null,
        val expiresAtMs: Long? = null,
        val stopRequested: Boolean = false,
        /** The phone mode (`normal`, `meeting`, `focus`, `night`, `driving`); owned by the modes code, written beside the switches. */
        val mode: String = HqState.MODE_NORMAL,
    )

    data class AgentFact(val id: String, val name: String, val lane: String, val state: String, val task: String?, val quota: String? = null)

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
                .put("quota", a.quota ?: JSONObject.NULL)
        }))
        put("approvals", approvals)
        put("newestApproval", newestApproval ?: JSONObject.NULL)
        put("approvalItems", JSONArray(approvalItems.map { a ->
            JSONObject().put("id", a.id).put("helper", a.helper).put("summary", a.summary).apply { if (a.reach != null) put("reach", a.reach) }
        }))
        put("approvalErrorAt", approvalErrorAt)
        put("recentNotes", JSONArray(recentNotes.map { n ->
            JSONObject().put("path", n.path).put("title", n.title).put("folder", n.folder).put("modifiedAtMs", n.modifiedAtMs)
        }))
        put("calendarEvents", JSONArray(calendarEvents.map { e ->
            JSONObject().put("startMs", e.startMs).put("endMs", e.endMs).put("allDay", e.allDay).put("title", e.title)
        }))
        put("askItems", JSONArray(askItems.map { a ->
            JSONObject().put("id", a.id).put("title", a.title).put("questionId", a.questionId ?: JSONObject.NULL)
                .put("options", JSONArray(a.options.map { o -> JSONObject().put("id", o.id).put("label", o.label) }))
        }))
        put("tasks", JSONObject().put("running", tasksRunning).put("activeTitle", activeTitle ?: JSONObject.NULL))
        put("scene", scene().name.lowercase())
        put("updatedAt", updatedAtMs)
        put("control", JSONObject().apply {
            put("rungs", JSONObject().also { o -> (1..RUNGS).forEach { o.put(it.toString(), it in control.rungs) } })
            put("acting", control.acting)
            put("actingRung", control.actingRung ?: JSONObject.NULL)
            put("expiresAt", control.expiresAtMs ?: JSONObject.NULL)
            put("stopRequested", control.stopRequested)
            put("mode", control.mode)
        })
    }.toString()

    companion object {
        const val VERSION = 1
        /** The control ladder has rungs 1 to 4; rung 0 needs no switch. */
        const val RUNGS = 4
        const val MODE_NORMAL = "normal"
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
                    AgentFact(it.optString("id"), it.optString("name"), it.optString("lane"), it.optString("state"), it.optStringOrNull("task"), it.optStringOrNull("quota"))
                },
                approvals = o.optInt("approvals"),
                newestApproval = o.optStringOrNull("newestApproval"),
                tasksRunning = tasks.optInt("running"),
                activeTitle = tasks.optStringOrNull("activeTitle"),
                updatedAtMs = o.optLong("updatedAt"),
                control = controlFrom(o.optJSONObject("control")),
                approvalItems = listOfObjects(o.optJSONArray("approvalItems")).mapNotNull {
                    ApprovalItem(it.optString("id").ifBlank { return@mapNotNull null }, it.optString("helper"), it.optString("summary"), it.optString("reach").ifBlank { null })
                },
                approvalErrorAt = o.optLong("approvalErrorAt"),
                recentNotes = listOfObjects(o.optJSONArray("recentNotes")).mapNotNull {
                    RecentNote(it.optString("path").ifBlank { return@mapNotNull null }, it.optString("title"), it.optString("folder"), it.optLong("modifiedAtMs"))
                },
                calendarEvents = listOfObjects(o.optJSONArray("calendarEvents")).mapNotNull {
                    CalendarEvent(it.optLong("startMs"), it.optLong("endMs"), it.optBoolean("allDay"), it.optString("title"))
                },
                askItems = listOfObjects(o.optJSONArray("askItems")).mapNotNull {
                    AskItem(
                        it.optString("id").ifBlank { return@mapNotNull null },
                        it.optString("title"),
                        it.optStringOrNull("questionId"),
                        listOfObjects(it.optJSONArray("options")).mapNotNull { c ->
                            AskChoice(c.optString("id").ifBlank { return@mapNotNull null }, c.optString("label"))
                        },
                    )
                },
            )
        } catch (e: org.json.JSONException) {
            HqState()
        }

        private fun controlFrom(c: JSONObject?): ControlFacts {
            if (c == null) return ControlFacts()
            val rungs = c.optJSONObject("rungs") ?: JSONObject()
            return ControlFacts(
                rungs = (1..RUNGS).filter { rungs.optBoolean(it.toString()) }.toSet(),
                acting = c.optBoolean("acting"),
                actingRung = if (c.isNull("actingRung")) null else c.optInt("actingRung"),
                expiresAtMs = if (c.isNull("expiresAt")) null else c.optLong("expiresAt"),
                stopRequested = c.optBoolean("stopRequested"),
                mode = c.optString("mode", MODE_NORMAL).ifBlank { MODE_NORMAL },
            )
        }

        private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else optString(key).ifBlank { null }

        private fun listOfObjects(array: JSONArray?): List<JSONObject> =
            if (array == null) emptyList() else (0 until array.length()).mapNotNull { array.optJSONObject(it) }

        /** Maps a helper row's agent status to the three states the launcher draws. */
        fun agentState(agentStatus: String): String = when (agentStatus) {
            "working" -> STATE_WORKING
            "blocked" -> STATE_WAITING
            else -> STATE_IDLE
        }
    }
}
