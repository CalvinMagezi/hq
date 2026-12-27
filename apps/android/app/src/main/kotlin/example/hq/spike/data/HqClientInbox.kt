package example.hq.spike.data

import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject

// The inbox calls of [HqClient]: notifications, answers, session keys and the undo restores.

/** Undo's restore calls: 200 puts the item back, 409 (surfaced as [HqUnavailable.status]) means it changed or 10 minutes passed. */
suspend fun HqClient.restoreNotification(id: String) { send(authed("/api/notifications/${java.net.URLEncoder.encode(id, "UTF-8")}/restore").post(HqClient.EMPTY_JSON).build()) { } }

/** Undoes a deleted spending limit by sending the limits as they were. */
suspend fun HqClient.restoreBudgets(limits: JSONObject) { send(authed("/api/budgets").put(json(limits)).build()) { } }

/** The inbox, newest first. [state] is pending, approved, dismissed, resolved or history; null for all. */
suspend fun HqClient.notifications(state: String?, limit: Int = 50, keep: (String) -> Unit = {}): HqClient.InboxList =
    send(authed("/api/notifications?limit=$limit" + (state?.let { "&state=$it" } ?: "")).build()) { text -> inboxList(text).also { keep(text) } }

/** A notifications reply as HQ sends it. */
internal fun inboxList(text: String): HqClient.InboxList {
    val o = JSONObject(text)
    return HqClient.InboxList(
        o.optJSONArray("notifications").objects().map(::inboxItem),
        o.optInt("unread_count", 0), o.optInt("pending_approvals_count", 0),
        if (o.has("needs_you_owner_only")) o.optInt("needs_you_owner_only") else null,
        if (o.has("needs_you_helpers")) o.optInt("needs_you_helpers") else null,
        o.optInt("expired_count", 0),
        sectioned = o.has("away_count"),
    )
}

/** One item of the inbox as HQ sends it. */
internal fun inboxItem(n: JSONObject): HqClient.InboxItem {
    val meta = n.optJSONObject("metadata")
    val extra = meta?.optJSONObject("extra")
    return HqClient.InboxItem(
        n.getString("id"), n.optString("kind", ""), n.optString("title", ""), n.optString("description", ""), n.optString("state", ""),
        n.optString("created_at", ""), meta?.optStringOrNull("link"), extra?.optStringOrNull("source_task"), extra?.optStringOrNull("val_kind"),
        n.optJSONArray("actions").strings(), alertDialog(meta), approvalFacts(meta),
        signInDevice(meta), n.optBoolean("silenced", false),
        if (n.has("owner_only")) n.optBoolean("owner_only") else null, n.optStringOrNull("source_group"), n.optStringOrNull("expired_reason"),
        siteApprovals(n, meta), openLabel = extra?.optStringOrNull("open_label"),
        read = if (n.has("read")) n.optBoolean("read") else null,
        file = meta?.optStringOrNull("artifact_path"),
        chat = n.optStringOrNull("chat"),
        hasChat = n.has("chat"),
        chatTopic = TopicRef.from(n.optJSONObject("chat_topic")),
        ask = AskFacts.parse(meta),
        reach = ReachFacts.parse(n.optJSONObject("reach")),
        waiting = WaitingFacts.parse(n.optJSONObject("waiting")),
        section = n.optStringOrNull("section"),
        request = requestView(meta),
        outcome = meta?.optStringOrNull("outcome"),
    )
}

/** Marks every update read, which is what "Mark all as read" asks. */
suspend fun HqClient.markAllRead() { postJson("/api/notifications/read-all") }

/** Marks one update read: the owner opened it. */
suspend fun HqClient.markRead(id: String) { postJson("/api/notifications/${java.net.URLEncoder.encode(id, "UTF-8")}/read") }

/** Empties the Done list. */
suspend fun HqClient.clearDone() { postJson("/api/notifications/clear-done") }

/** Records the owner's answer: approve, allow_task, allow_repo, allow_starter, reject or dismiss. */
suspend fun HqClient.answerNotification(id: String, action: String, starter: String? = null, minutes: Long? = null, until: Long? = null, from: String? = null, note: String? = null) {
    val body = JSONObject().put("action", action)
    // Where the answer came from, so HQ checks it against what that place was offered. Sent only for an item HQ judged.
    if (!from.isNullOrBlank()) body.put("from", from)
    if (!starter.isNullOrBlank()) body.put("starter", starter)
    // A reminder's Snooze: when it rings again. `until` (epoch seconds) wins over `minutes`.
    if (minutes != null) body.put("minutes", minutes)
    if (until != null) body.put("until", until)
    // With a no to a connection's request: why, for it to read.
    if (!note.isNullOrBlank()) body.put("note", note)
    send(authed("/api/notifications/${java.net.URLEncoder.encode(id, "UTF-8")}/action").post(json(body)).build()) { }
}

/**
 * Answers the dialog behind a helper's notice: [choice] is approve (the yes-once answer the server named) or decline. The
 * server sends it to that dialog only; 409 means it was answered elsewhere or the helper moved on.
 */
suspend fun HqClient.answerDialog(id: String, choice: String) {
    send(authed("/api/notifications/${java.net.URLEncoder.encode(id, "UTF-8")}/answer").post(JSONObject().put("choice", choice).toString().toRequestBody("application/json".toMediaType())).build()) { }
}

/** Types keys such as enter or esc into a helper's terminal. 409 means it is no longer at a prompt. */
suspend fun HqClient.sendSessionKeys(sessionId: String, keys: List<String>) {
    send(authed("/api/harness-sessions/${java.net.URLEncoder.encode(sessionId, "UTF-8")}/send").post(JSONObject().put("keys", JSONArray(keys)).toString().toRequestBody("application/json".toMediaType())).build()) { }
}

/** Marks outside-text replies in [threadId] up to [through] as reviewed by the owner; returns how many were cleared. */
suspend fun HqClient.markThreadReviewed(threadId: String, through: String): Int =
    send(
        authed("/api/chat/threads/${java.net.URLEncoder.encode(threadId, "UTF-8")}/reviewed")
            .post(json(JSONObject().put("through", through)))
            .build(),
    ) { text ->
        JSONObject(text).optInt("reviewed", 0)
    }

/** The longest a "Not now" waits before HQ asks again, in minutes: the server's own default. */
const val ASK_SNOOZE_MINUTES = 240

/**
 * Sends the owner's answers to a question HQ asked: [answers] is `{question id: {options: [ids], other: text or null}}`. The server
 * records them and wakes HQ, and its reply may carry a sentence for the chat ([AskLine]). 409 means it was answered, dismissed or lapsed first; 400 carries the server's plain words.
 */
suspend fun HqClient.answerAsk(askId: String, answers: JSONObject): AskLine.Line =
    send(authed("/api/asks/${java.net.URLEncoder.encode(askId, "UTF-8")}/answer").post(json(JSONObject().put("answers", answers))).build(), parse = AskLine::parse)

/** Not now on a question: it stays open and HQ asks again after [minutes]. */
suspend fun HqClient.snoozeAsk(askId: String, minutes: Int = ASK_SNOOZE_MINUTES) {
    send(authed("/api/asks/${java.net.URLEncoder.encode(askId, "UTF-8")}/snooze").post(json(JSONObject().put("minutes", minutes))).build()) { }
}

/** What one Approve all did: how many cards were approved and how many were left waiting for their own look. */
data class BatchResult(val approved: Int, val left: Int)

/**
 * Approves several low-risk cards at once. HQ checks every id again (an approval that loses something, must be read first or is not
 * low risk is skipped and stays waiting) and answers each by the ordinary approve, so nothing is approved here that one tap could not.
 */
suspend fun HqClient.approveLowRisk(ids: List<String>): BatchResult =
    send(authed("/api/notifications/approve-low-risk").post(json(JSONObject().put("ids", JSONArray(ids)))).build()) { text ->
        val o = JSONObject(text)
        BatchResult(o.optJSONArray("approved")?.length() ?: 0, o.optJSONArray("skipped")?.length() ?: 0)
    }

/** A finished piece of work waiting for one tap. [itemId] is the inbox item that carries its answer. */
data class StagedHandoff(val itemId: String?, val kind: String, val tainted: Boolean, val replaces: Boolean)

suspend fun HqClient.handoffs(): List<StagedHandoff> = send(authed("/api/handoffs").get().build()) { text ->
    val rows = JSONObject(text).optJSONArray("handoffs") ?: JSONArray()
    (0 until rows.length()).map { rows.getJSONObject(it) }.map { o ->
        StagedHandoff(o.optString("item_id").takeIf { !o.isNull("item_id") && it.isNotBlank() }, o.optString("kind"), o.optBoolean("tainted", true), o.optBoolean("replace", true))
    }
}

data class FiledHandoffs(val filed: Int, val failed: Int)

/** Files every waiting note that is safe to file together. HQ decides which; the rest stays for a look. */
suspend fun HqClient.fileSafeHandoffs(): FiledHandoffs =
    send(authed("/api/handoffs/file-safe").post(json(JSONObject())).build()) { text ->
        val o = JSONObject(text)
        FiledHandoffs(o.optInt("filed"), o.optInt("failed"))
    }
