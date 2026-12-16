package example.hq.spike.data

import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject

// The helper calls of [HqClient]: the list, its screens, starting, following and stopping.

/** The agent sessions this chat watches. */
suspend fun HqClient.watchedSessions(threadId: String): List<WatchedSession> =
    send(authed("/api/threads/${java.net.URLEncoder.encode(threadId, "UTF-8")}/sessions").build()) { example.hq.spike.data.watchedSessions(it) }

/** Turns Drive on or off for a watched session and returns it as saved. 409 means HQ refused to turn it on; 404 that it is no longer watched. */
suspend fun HqClient.setSessionDrive(id: String, drive: Boolean): WatchedSession =
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/drive").post(JSONObject().put("drive", drive).toString().toRequestBody("application/json".toMediaType())).build()) {
        WatchedSession.from(JSONObject(it).getJSONObject("session"))
    }

/** Stops the chat watching a session; the server also switches its Drive off. */
suspend fun HqClient.unwatchSession(id: String) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/unwatch").post(HqClient.EMPTY_JSON).build()) { }
}

/** Every helper, newest first, including stopped ones. */
suspend fun HqClient.helpers(): List<HqClient.HelperRow> = send(authed("/api/harness-sessions").build()) { helperRows(it) }

suspend fun HqClient.helperScreen(id: String, lines: Int = HqClient.SCREEN_LINES): HqClient.HelperScreen =
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/screen?lines=$lines").build()) {
        val o = JSONObject(it)
        HqClient.HelperScreen(o.optJSONArray("lines").strings(), o.optString("source", "") == "live")
    }

/** Types a line into a helper. 409 means it is waiting at a prompt and must be answered there first. */
suspend fun HqClient.sendHelperText(id: String, text: String) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/send").post(JSONObject().put("text", text).toString().toRequestBody("application/json".toMediaType())).build()) { }
}

suspend fun HqClient.stopHelper(id: String) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/stop").post(HqClient.EMPTY_JSON).build()) { }
}

/** Takes back the approval a helper was started under with its sandbox off. It stops the helper, which stays resumable and resumes sandboxed. */
suspend fun HqClient.revokeUnsandboxed(id: String) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/revoke-unsandboxed").post(HqClient.EMPTY_JSON).build()) { }
}

/** What one press of Stop everything did: the server's one-sentence receipt, and whether every step went through. */
data class StopEverythingResult(val summary: String, val complete: Boolean)

/** Takes back every permission, declines what waits, ends sandbox-off approvals and stops every helper. Nothing is kept, so there is nothing to send. */
suspend fun HqClient.stopEverything(): StopEverythingResult =
    send(authed("/api/stop-everything").post(HqClient.EMPTY_JSON).build()) { text ->
        val json = JSONObject(text)
        StopEverythingResult(json.optString("summary"), (json.optJSONObject("report")?.optJSONArray("failed")?.length() ?: 0) == 0)
    }

/** Opens the chat that follows this helper, making one if no chat does yet; returns that chat's id. Asking again returns the same chat. */
suspend fun HqClient.followHelper(id: String): String =
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/adopt").post(HqClient.EMPTY_JSON).build()) { JSONObject(it).optString("thread_id") }

suspend fun HqClient.renameHelper(id: String, label: String) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/rename").post(JSONObject().put("label", label).toString().toRequestBody("application/json".toMediaType())).build()) { }
}

/** Starts a helper in a new folder on [host], given its first instruction; returns the new session's id. */
suspend fun HqClient.startHelper(harness: String, host: String, prompt: String, label: String, note: String? = null, taskId: String? = null, repo: String? = null): String =
    send(
        authed("/api/harness-sessions").post(JSONObject().put("harness", harness).put("host", host).put("prompt", prompt).put("label", label).put("note", note).put("task_id", taskId).put("repo", repo).toString().toRequestBody("application/json".toMediaType())).build(),
        caller = startHttp,
    ) { JSONObject(it).getString("session_id") }

/** The computers helpers can run on, and whether each answered. */
suspend fun HqClient.helperHosts(): List<HqClient.HelperHost> = send(authed("/api/workbench/hosts").build()) { text ->
    val root = JSONObject(text)
    val every = root.optJSONArray("harnesses").strings()
    root.optJSONArray("hosts").objects().mapNotNull { h -> h.optStringOrNull("host")?.let { HqClient.HelperHost(it, h.optBoolean("reachable", false), h.optStringOrNull("error"), h.optJSONArray("agents")?.strings() ?: every) } }
}

/** Structured diff response returned by `GET /api/harness-sessions/{id}/diff`. */
data class EdgeDiffResponse(
    val sessionId: String,
    val repo: String,
    val branch: String,
    val phase: String,
    val prUrl: String?,
    val summary: EdgeDiffSummary,
)

/** Reads the compact structured diff summary for an `hq-edge` session. */
suspend fun HqClient.edgeDiff(id: String): EdgeDiffResponse =
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(id, "UTF-8")}/diff").build()) { text ->
        val o = JSONObject(text)
        EdgeDiffResponse(
            sessionId = o.optString("session_id", id),
            repo = o.optString("repo", ""),
            branch = o.optString("branch", ""),
            phase = o.optString("phase", ""),
            prUrl = o.optStringOrNull("pr_url"),
            summary = EdgeDiffSummary.from(o.optJSONObject("diff_summary")) ?: EdgeDiffSummary(),
        )
    }

/** Notifies the local Rust daemon when Android loses or regains network connectivity. */
suspend fun HqClient.notifyEdgeNetwork(online: Boolean) {
    send(
        authed("/api/edge/network")
            .post(JSONObject().put("online", online).toString().toRequestBody("application/json".toMediaType()))
            .build(),
    ) { }
}
