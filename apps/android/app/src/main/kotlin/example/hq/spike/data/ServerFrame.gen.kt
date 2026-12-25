// Generated from crates/hq-core/src/frames.rs. Do not edit. Regenerate with:
// HQ_WRITE_FRAMES=1 cargo test -p hq-core --test frames_generated

package example.hq.spike.data

import org.json.JSONArray
import org.json.JSONObject

/** One frame of the chat socket. */
internal sealed interface ServerFrame {
    data class TurnStart(val threadId: String?, val userMessage: JSONObject?, val recordedVia: String?, val clientId: String?, val replaceFrom: String?, val source: String?, val topic: String?, val topicChat: JSONObject?) : ServerFrame
    data class TextDelta(val threadId: String?, val content: String, val thinking: Boolean) : ServerFrame
    data class ReasoningDelta(val threadId: String?, val content: String) : ServerFrame
    data class ToolPreparing(val threadId: String?, val toolCallId: String, val toolName: String, val step: JSONObject?) : ServerFrame
    data class ToolStart(val threadId: String?, val toolCallId: String, val toolName: String, val args: String, val step: JSONObject?) : ServerFrame
    data class ToolProgress(val threadId: String?, val toolCallId: String, val message: String) : ServerFrame
    data class ToolEnd(val threadId: String?, val toolCallId: String, val toolName: String, val result: String, val helpers: JSONArray?) : ServerFrame
    data class AdvisorStart(val threadId: String?, val callId: String, val advisor: String, val family: String, val lens: String) : ServerFrame
    data class AdvisorEnd(val threadId: String?, val callId: String, val advisor: String, val family: String, val lens: String, val verdict: String, val headline: String, val points: List<String>, val blindSpots: List<String>, val durationMs: Long) : ServerFrame
    data class StepCredits(val threadId: String?, val turn: Long, val delta: Double?) : ServerFrame
    data class Failed(val threadId: String?, val content: String) : ServerFrame
    data class TurnEnd(val threadId: String?, val messageId: String?, val stopped: Boolean, val waitingForOwner: Boolean, val forOwner: Boolean, val needsOwner: Boolean, val pulseTry: Long?, val topicChat: JSONObject?) : ServerFrame
    data class ReplyNotice(val threadId: String?, val count: Long, val needs: Boolean, val topic: JSONObject?) : ServerFrame
    data class StreamUpdate(val threadId: String?, val streamThreadId: String, val messageId: String, val title: String, val status: String, val clientId: String?, val userMessage: JSONObject?, val reply: JSONObject?) : ServerFrame
    data class ThreadTitle(val threadId: String?, val title: String) : ServerFrame
    data class ThreadPrivate(val threadId: String?, val private: Boolean) : ServerFrame
    data class MessageStarred(val threadId: String?, val messageId: String, val starredAt: String?) : ServerFrame
    data class ChatRejected(val threadId: String?, val clientId: String?, val reason: String, val running: Boolean, val locked: Boolean, val affected: JSONObject?) : ServerFrame
    data class ChatDuplicate(val threadId: String?, val clientId: String, val messageId: String?) : ServerFrame
    data class SteerAccepted(val threadId: String?, val clientId: String?, val content: String, val recordedVia: String?) : ServerFrame
    data class SteerApplied(val threadId: String?, val userMessage: JSONObject?, val recordedVia: String?, val clientId: String?, val source: String?, val topic: String?) : ServerFrame
    data class SubagentStart(val threadId: String?, val run: JSONObject?) : ServerFrame
    data class SubagentEnd(val threadId: String?, val runId: String?, val state: String?, val run: JSONObject?) : ServerFrame
    data class ReplySoFar(val threadId: String?, val running: Boolean, val content: String?, val messageId: String?) : ServerFrame
    data class StreamLag(val skipped: Long) : ServerFrame
    data class SessionsSync(val threadId: String?) : ServerFrame
    data class RelayMessage(val threadId: String?, val messageId: String, val platform: String, val recordedVia: String?, val externalId: String?, val role: String, val content: String, val createdAt: String) : ServerFrame

    companion object {
        /** Null for a frame that is not declared with the others. */
        fun parse(o: JSONObject): ServerFrame? = when (o.optString("type")) {
            "turn_start" -> TurnStart(o.optStringOrNull("thread_id"), o.optJSONObject("user_message"), o.optStringOrNull("recorded_via"), o.optStringOrNull("client_id"), o.optStringOrNull("replace_from"), o.optStringOrNull("source"), o.optStringOrNull("topic"), o.optJSONObject("topic_chat"))
            "text_delta" -> TextDelta(o.optStringOrNull("thread_id"), o.optString("content"), o.optBoolean("thinking", false))
            "reasoning_delta" -> ReasoningDelta(o.optStringOrNull("thread_id"), o.optString("content"))
            "tool_preparing" -> ToolPreparing(o.optStringOrNull("thread_id"), o.optString("tool_call_id"), o.optString("tool_name"), o.optJSONObject("step"))
            "tool_start" -> ToolStart(o.optStringOrNull("thread_id"), o.optString("tool_call_id"), o.optString("tool_name"), o.optString("args"), o.optJSONObject("step"))
            "tool_progress" -> ToolProgress(o.optStringOrNull("thread_id"), o.optString("tool_call_id"), o.optString("message"))
            "tool_end" -> ToolEnd(o.optStringOrNull("thread_id"), o.optString("tool_call_id"), o.optString("tool_name"), o.optString("result"), o.optJSONArray("helpers"))
            "advisor_start" -> AdvisorStart(o.optStringOrNull("thread_id"), o.optString("call_id"), o.optString("advisor"), o.optString("family"), o.optString("lens"))
            "advisor_end" -> AdvisorEnd(o.optStringOrNull("thread_id"), o.optString("call_id"), o.optString("advisor"), o.optString("family"), o.optString("lens"), o.optString("verdict"), o.optString("headline"), o.optJSONArray("points").texts(), o.optJSONArray("blind_spots").texts(), o.optLong("duration_ms", 0))
            "step_credits" -> StepCredits(o.optStringOrNull("thread_id"), o.optLong("turn", 0), if (o.isNull("delta")) null else o.optDouble("delta"))
            "error" -> Failed(o.optStringOrNull("thread_id"), o.optString("content"))
            "turn_end" -> TurnEnd(o.optStringOrNull("thread_id"), o.optStringOrNull("message_id"), o.optBoolean("stopped", false), o.optBoolean("waiting_for_owner", false), o.optBoolean("for_owner", false), o.optBoolean("needs_owner", false), if (o.isNull("pulse_try")) null else o.optLong("pulse_try"), o.optJSONObject("topic_chat"))
            "reply_notice" -> ReplyNotice(o.optStringOrNull("thread_id"), o.optLong("count", 0), o.optBoolean("needs", false), o.optJSONObject("topic"))
            "stream_update" -> StreamUpdate(o.optStringOrNull("thread_id"), o.optString("stream_thread_id"), o.optString("message_id"), o.optString("title"), o.optString("status"), o.optStringOrNull("client_id"), o.optJSONObject("user_message"), o.optJSONObject("reply"))
            "thread_title" -> ThreadTitle(o.optStringOrNull("thread_id"), o.optString("title"))
            "thread_private" -> ThreadPrivate(o.optStringOrNull("thread_id"), o.optBoolean("private", false))
            "message_starred" -> MessageStarred(o.optStringOrNull("thread_id"), o.optString("message_id"), o.optStringOrNull("starred_at"))
            "chat_rejected" -> ChatRejected(o.optStringOrNull("thread_id"), o.optStringOrNull("client_id"), o.optString("reason"), o.optBoolean("running", false), o.optBoolean("locked", false), o.optJSONObject("affected"))
            "chat_duplicate" -> ChatDuplicate(o.optStringOrNull("thread_id"), o.optString("client_id"), o.optStringOrNull("message_id"))
            "steer_accepted" -> SteerAccepted(o.optStringOrNull("thread_id"), o.optStringOrNull("client_id"), o.optString("content"), o.optStringOrNull("recorded_via"))
            "steer_applied" -> SteerApplied(o.optStringOrNull("thread_id"), o.optJSONObject("user_message"), o.optStringOrNull("recorded_via"), o.optStringOrNull("client_id"), o.optStringOrNull("source"), o.optStringOrNull("topic"))
            "subagent_start" -> SubagentStart(o.optStringOrNull("thread_id"), o.optJSONObject("run"))
            "subagent_end" -> SubagentEnd(o.optStringOrNull("thread_id"), o.optStringOrNull("run_id"), o.optStringOrNull("state"), o.optJSONObject("run"))
            "reply_so_far" -> ReplySoFar(o.optStringOrNull("thread_id"), o.optBoolean("running", false), o.optStringOrNull("content"), o.optStringOrNull("message_id"))
            "stream_lag" -> StreamLag(o.optLong("skipped", 0))
            "sessions:sync" -> SessionsSync(o.optStringOrNull("thread_id"))
            "relay_message" -> RelayMessage(o.optStringOrNull("thread_id"), o.optString("message_id"), o.optString("platform"), o.optStringOrNull("recorded_via"), o.optStringOrNull("external_id"), o.optString("role"), o.optString("content"), o.optString("created_at"))
            else -> null
        }

        private fun JSONArray?.texts(): List<String> = if (this == null) emptyList() else (0 until length()).map { optString(it) }
    }
}
