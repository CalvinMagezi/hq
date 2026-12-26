package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject

/** One changed file in the `diff` payload of an `hq-edge` session. */
data class EdgeDiffFile(
    val path: String,
    val added: Int,
    val removed: Int,
    val outOfScope: Boolean = false,
    val hunks: List<String> = emptyList(),
    val uncounted: Boolean = false,
)

/**
 * The compact `diff` payload Rust sends in `edge:progress` frames and `/api/harness-sessions/{id}/diff`:
 * `files` (count), `added`, `removed`, `changed` (the listed files), `more`, `approx`, and `out_of_scope`
 * (every changed path outside the declared scope).
 */
data class EdgeDiffSummary(
    val totalAdded: Int = 0,
    val totalRemoved: Int = 0,
    val files: List<EdgeDiffFile> = emptyList(),
    /** Every changed file; [files] lists only the first ones. */
    val filesChanged: Int = files.size,
    /** Size of the full `out_of_scope` list, which can name files beyond the ones in [files]. */
    val outOfScopeCount: Int = files.count { it.outOfScope },
) {
    val hasOutOfScope: Boolean get() = outOfScopeCount > 0 || files.any { it.outOfScope }
    val isEmpty: Boolean get() = files.isEmpty()

    companion object {
        fun from(o: JSONObject?): EdgeDiffSummary? {
            if (o == null) return null
            val outside = o.optJSONArray("out_of_scope").strings().toSet()
            val approx = o.optBoolean("approx", false)
            val arr: JSONArray? = o.optJSONArray("changed")
            val files = (0 until (arr?.length() ?: 0)).mapNotNull { i ->
                val f = arr?.optJSONObject(i) ?: return@mapNotNull null
                val path = f.optString("path", "")
                EdgeDiffFile(
                    path = path,
                    added = f.optInt("added", 0),
                    removed = f.optInt("removed", 0),
                    outOfScope = path in outside,
                    uncounted = approx,
                )
            }
            return EdgeDiffSummary(
                totalAdded = o.optInt("added", 0),
                totalRemoved = o.optInt("removed", 0),
                files = files,
                filesChanged = o.optInt("files", files.size),
                outOfScopeCount = outside.size,
            )
        }
    }
}

/** What the server broadcasts on `/ws`, for every chat. Filter on [threadId]. */
sealed interface ChatEvent {
    data class TurnStart(val threadId: String?, val clientId: String?, val userMessage: StoredMessage?, val replaceFrom: String? = null) : ChatEvent
    data class Text(val threadId: String?, val text: String) : ChatEvent
    data class Reasoning(val threadId: String?, val text: String) : ChatEvent
    data class ToolStarted(val threadId: String?, val step: ToolStep) : ChatEvent
    data class ToolProgress(val threadId: String?, val toolCallId: String, val message: String) : ChatEvent
    data class ToolFinished(val threadId: String?, val toolCallId: String, val result: String?) : ChatEvent
    /** An advisor was asked for a second opinion on the reply being written. */
    data class AdvisorStarted(val threadId: String?, val running: AdviceRunning) : ChatEvent
    /** The advisor answered; [advice] is the same row that is later saved in `meta.advice`. */
    data class AdvisorFinished(val threadId: String?, val advice: Advice) : ChatEvent
    data class TurnEnd(val threadId: String?, val messageId: String?, val stopped: Boolean, val waitingForOwner: Boolean = false) : ChatEvent
    /**
     * HQ decided that [count] replies to the owner, given while no device showed the chat, are worth one alert. [needs] when one of
     * them asks the owner something. The server folds bursts and ignores helper turns; the phone only shows it.
     */
    data class ReplyNotice(val threadId: String?, val count: Int, val needs: Boolean, /** The topic whose own chat was answered; null for the main chat and for a fold of several. */ val topic: TopicRef? = null) : ChatEvent
    data class Failed(val threadId: String?, val message: String) : ChatEvent
    data class Rejected(val clientId: String?, val threadId: String?, val reason: String, val running: Boolean) : ChatEvent
    data class Titled(val threadId: String, val title: String) : ChatEvent

    /** A message sent while HQ was working: HQ holds it and will use it at its next step. [content] is what was said. */
    data class SteerAccepted(val threadId: String?, val clientId: String?, val content: String) : ChatEvent

    /** HQ took the message into the reply it is writing; [userMessage] is the saved copy. The reply is not restarted. */
    data class SteerApplied(val threadId: String?, val clientId: String?, val userMessage: StoredMessage?) : ChatEvent

    /**
     * A job beside the chat [threadId] started or changed. [userMessage] comes once, when it starts: the owner's saved message
     * with its card. [reply] comes when it ends: the answer, posted into the main chat.
     */
    data class StreamUpdate(val threadId: String?, val messageId: String, val mark: StreamMark, val clientId: String?, val userMessage: StoredMessage?, val reply: StoredMessage?) : ChatEvent

    /** HQ already has a message with this client id (a resend whose first answer was lost): no second copy, no second reply. */
    data class Duplicate(val clientId: String?, val threadId: String?, val messageId: String?) : ChatEvent
    /** The owner starred a message or took the star off, here or on another device; [starredAt] is null when it is off. */
    data class Starred(val threadId: String?, val messageId: String, val starredAt: String?) : ChatEvent
    data class Lagged(val skipped: Int) : ChatEvent

    /** A watched agent session of this chat changed (status, Drive, or it was added or dropped). */
    data class SessionsChanged(val threadId: String?) : ChatEvent

    /** HQ's answer to `resume`: while [running] the reply so far, else the id of the thread's last saved message. */
    data class ReplySoFar(val threadId: String?, val running: Boolean, val content: String, val messageId: String?) : ChatEvent

    /** Topics of a chat changed (a fold, a rename, a merge, a settle): a client holding a smaller [rev] refetches what it shows. */
    data class TopicsSync(val threadId: String?, val rev: Long, val topicIds: List<String>) : ChatEvent

    /** The daily brief changed: made, answered or taken back, here or on another device. */
    data object BriefsChanged : ChatEvent
    /** What HQ or an agent is doing on a screen changed. */
    data object ScreenChanged : ChatEvent

    /** An HQ Suite edit (the phone's, the web's or an agent's) wrote the note at [path]; [hash] is its new revision. */
    data class NoteEdited(val path: String, val hash: String?) : ChatEvent

    /** HQ asks the phone to do something on the device and report back; [payload] is the action's own fields. */
    data class DeviceAction(val actionId: String, val threadId: String?, val name: String, val version: Int, val payload: JSONObject, val expiresAt: String?) : ChatEvent

    /** Live progress event pushed from the local Rust `hq-edge` state machine over `/ws` (zero polling). */
    data class EdgeProgress(
        val sessionId: String,
        val phase: String,
        val repo: String,
        val branch: String,
        val filesTouched: List<String>,
        val filesTouchedCount: Int,
        val startedAtSec: Long,
        val prUrl: String?,
        val blockedReason: String?,
        val ownerThread: String?,
        val networkPaused: Boolean,
        val diffSummary: EdgeDiffSummary?,
    ) : ChatEvent

    companion object {
        /** Reads one frame. Frames this app does not use (credits, other tabs' bookkeeping) give null. */
        fun parse(frame: String): ChatEvent? {
            val o = try { JSONObject(frame) } catch (e: org.json.JSONException) { return null }
            ServerFrame.parse(o)?.let { return of(it) }
            val thread = o.optStringOrNull("thread_id")
            return when (o.optString("type")) {
                "topics:sync" -> TopicsSync(thread, o.optLong("rev", 0), o.optJSONArray("topic_ids").strings())
                "briefs:change" -> BriefsChanged
                "screen:change" -> ScreenChanged
                "device_action" -> deviceAction(o)
                "note_changed" -> o.optStringOrNull("path")?.let { NoteEdited(it,o.optStringOrNull("hash")) }
                "edge:progress" -> edgeProgress(o)
                else -> null
            }
        }

        /** The chat's frames, declared by the server (`ServerFrame.gen.kt`). Every one is named here, so a new one stops the build. */
        private fun of(f: ServerFrame): ChatEvent? = when (f) {
            is ServerFrame.TurnStart -> TurnStart(f.threadId, f.clientId, f.userMessage?.let(StoredMessage::from), f.replaceFrom)
            is ServerFrame.TextDelta -> if (f.thinking) null else Text(f.threadId, f.content)
            is ServerFrame.ReasoningDelta -> Reasoning(f.threadId, f.content)
            is ServerFrame.ToolStart -> ToolStarted(f.threadId, ToolStep(f.toolCallId, f.toolName, f.args.takeIf { it.isNotEmpty() }, null, null, f.step.toStepWords()))
            is ServerFrame.ToolProgress -> ToolProgress(f.threadId, f.toolCallId, f.message)
            is ServerFrame.ToolEnd -> ToolFinished(f.threadId, f.toolCallId, f.result)
            is ServerFrame.AdvisorStart -> f.callId.takeIf { it.isNotEmpty() }?.let { AdvisorStarted(f.threadId, AdviceRunning(it, f.advisor, f.family, f.lens)) }
            is ServerFrame.AdvisorEnd -> f.callId.takeIf { it.isNotEmpty() }?.let {
                val advice = Advice(it, f.advisor, f.family, f.lens, AdviceVerdict.of(f.verdict), f.headline, f.points, f.blindSpots, f.durationMs.coerceAtLeast(0))
                AdvisorFinished(f.threadId, advice)
            }
            is ServerFrame.TurnEnd -> TurnEnd(f.threadId, f.messageId, f.stopped, f.waitingForOwner)
            is ServerFrame.ReplyNotice -> ReplyNotice(f.threadId, f.count.toInt().coerceAtLeast(1), f.needs, TopicRef.from(f.topic))
            is ServerFrame.Failed -> Failed(f.threadId, f.content)
            is ServerFrame.ChatRejected -> Rejected(f.clientId, f.threadId, f.reason, f.running)
            is ServerFrame.SteerAccepted -> SteerAccepted(f.threadId, f.clientId, f.content)
            is ServerFrame.SteerApplied -> SteerApplied(f.threadId, f.clientId, f.userMessage?.let(StoredMessage::from))
            is ServerFrame.ChatDuplicate -> Duplicate(f.clientId.takeIf { it.isNotEmpty() }, f.threadId, f.messageId)
            is ServerFrame.StreamUpdate -> StreamStatus.from(f.status)?.let {
                StreamUpdate(f.threadId, f.messageId, StreamMark(f.streamThreadId, f.title, it), f.clientId, f.userMessage?.let(StoredMessage::from), f.reply?.let(StoredMessage::from))
            }
            is ServerFrame.ThreadTitle -> f.threadId?.let { Titled(it, f.title) }
            is ServerFrame.SessionsSync -> SessionsChanged(f.threadId)
            is ServerFrame.MessageStarred -> f.messageId.takeIf { it.isNotEmpty() }?.let { Starred(f.threadId, it, f.starredAt) }
            is ServerFrame.StreamLag -> Lagged(f.skipped.toInt())
            is ServerFrame.ReplySoFar -> ReplySoFar(f.threadId, f.running, f.content ?: "", f.messageId)
            // Frames the phone has no use for.
            is ServerFrame.ToolPreparing, is ServerFrame.StepCredits, is ServerFrame.ThreadPrivate,
            is ServerFrame.SubagentStart, is ServerFrame.SubagentEnd, is ServerFrame.RelayMessage,
            -> null
        }

        fun edgeProgress(o: JSONObject): EdgeProgress? {
            val id = o.optString("session_id").takeIf { it.isNotEmpty() } ?: return null
            val files = o.optJSONArray("files_touched").strings()
            return EdgeProgress(
                sessionId = id,
                phase = o.optString("phase", "cloning"),
                repo = o.optString("repo", ""),
                branch = o.optString("branch", ""),
                filesTouched = files,
                filesTouchedCount = o.optInt("files_touched_count", files.size),
                startedAtSec = o.optLong("started_at", 0L),
                prUrl = o.optStringOrNull("pr_url"),
                blockedReason = o.optStringOrNull("blocked_reason"),
                ownerThread = o.optStringOrNull("owner_thread"),
                networkPaused = o.optBoolean("network_paused", false),
                diffSummary = EdgeDiffSummary.from(o.optJSONObject("diff")),
            )
        }

        /** One `device_action` frame, or the same shape from the pending list; null when it has no id or payload. */
        fun deviceAction(o: JSONObject): DeviceAction? {
            val id = o.optString("action_id").takeIf { it.isNotEmpty() } ?: return null
            val payload = o.optJSONObject("payload") ?: return null
            return DeviceAction(id, o.optStringOrNull("thread_id"), o.optString("name"), o.optInt("v", 0), payload, o.optStringOrNull("expires_at"))
        }
    }
}
