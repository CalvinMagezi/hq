package example.hq.spike.data

import org.json.JSONObject

/** An agent session a chat watches, as `GET /api/threads/{id}/sessions` lists it. */
data class WatchedSession(
    val id: String,
    val label: String,
    val harness: String,
    /** "working", "idle", "blocked" or "done"; empty when HQ has not read it. */
    val agentStatus: String,
    /** Whether the agent's process runs; a session that ended can no longer be answered. */
    val running: Boolean,
    val pendingWake: Boolean,
    val taskDisplayId: String?,
    /** What the task is about, so the sheet says what the agent is doing, not only the task's number. */
    val taskTitle: String? = null,
    /** Set while the owner's approval to run this agent with its sandbox off is in force. */
    val unsandboxed: HqClient.Unsandboxed? = null,
    /** "done" (HQ is deciding), "closing" (closes by itself soon), "kept" (left open on purpose), or empty while it works. */
    val settle: String = "",
    /** The computer it runs on, as the server names it (`mac`, a machine name, or empty when unknown). */
    val host: String = "",
    /** The folder it works in, on that computer. */
    val cwd: String = "",
    /** What HQ told it to do, in HQ's words; empty when no goal was set. */
    val goal: String = "",
) {
    /** Waiting on someone: blocked at a prompt, or woken and not yet handled. */
    val needsAnswer: Boolean get() = running && (agentStatus == "blocked" || pendingWake)

    companion object {
        fun from(o: JSONObject) = WatchedSession(
            id = o.getString("id"),
            label = o.optStringOrNull("label").orEmpty(),
            harness = o.optString("harness", ""),
            agentStatus = o.optStringOrNull("agent_status").orEmpty(),
            running = o.optString("status", "") == "running",
            // A repeat ask to HQ about a finished helper is HQ's to answer, not the owner's.
            pendingWake = !o.isNull("pending_wake") && o.has("pending_wake") && o.optString("pending_wake") != "finish_ping",
            settle = o.optJSONObject("settle")?.optString("state", "").orEmpty(),
            taskDisplayId = o.optJSONObject("task")?.optStringOrNull("display_id"),
            taskTitle = o.optJSONObject("task")?.optStringOrNull("title"),
            unsandboxed = unsandboxedOf(o.optJSONObject("unsandboxed")),
            host = o.optStringOrNull("host").orEmpty(),
            cwd = o.optStringOrNull("cwd").orEmpty(),
            goal = o.optStringOrNull("goal").orEmpty(),
        )
    }
}

internal fun watchedSessions(text: String): List<WatchedSession> =
    JSONObject(text).optJSONArray("sessions").objects().map(WatchedSession::from)
