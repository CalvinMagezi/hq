package example.hq.spike.ui.chat

import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.helpers.LaneTone
import example.hq.spike.ui.helpers.Lanes
import java.time.Instant

/** One circle over the chat: a helper that runs now, as facts. The view turns them into a ring, initials and a caption. */
data class Story(
    val id: String,
    /** Two letters naming the agent (Claude, Codex, Copilot), so the circle says who it is at a glance. */
    val initials: String,
    /** What the helper is called: its label, else its agent. Shown under the circle. */
    val caption: String,
    val tone: LaneTone,
    /** Share of its lane's allowance still left, 0 to 100; null when the allowance cannot be read, which is never drawn as empty. */
    val leftPercent: Int?,
    val waiting: Boolean,
    /** The chat has no session to open for it, so tapping it leads to Work. */
    val toWork: Boolean = false,
)

/** The rules behind the circles, pure so they are tested without a phone. */
object HelperStories {
    private val KNOWN = mapOf("claude" to "CL", "codex" to "CX", "copilot" to "CP", "opencode" to "OC", "cursor" to "CU", "agy" to "AG", "hermes" to "HE", "openclaw" to "OW")

    /** Two letters for the agent the helper runs on. A helper kind with no entry gets the first two letters of its name. */
    fun initials(harness: String): String {
        KNOWN[Lanes.laneOf(harness.lowercase())]?.let { return it }
        val letters = harness.filter { it.isLetter() }.uppercase()
        return if (letters.isEmpty()) "?" else letters.take(2)
    }

    /** Where the ring starts the sweep: a full ring at 100, none at 0, and a sliver kept for any allowance that is not quite spent. */
    fun sweepFraction(leftPercent: Int): Float = when {
        leftPercent <= 0 -> 0f
        leftPercent >= 100 -> 1f
        else -> (leftPercent / 100f).coerceAtLeast(MIN_SLIVER)
    }

    /**
     * One circle per helper in the Work list, so the circles, that list and its count never disagree. A helper this chat
     * watches brings its name and its lane's allowance and opens its details. Any other leads to Work: one of HQ's own
     * (captioned [here], since they all share one agent, with an empty ring) or a helper the chat does not watch.
     */
    fun stories(ui: SessionsUi, work: List<WorkItem>, fallbackName: String, here: String, now: Instant = Instant.now()): List<Story> {
        val watched = ui.sessions.associateBy { it.id }
        return work.filterNot { it.job }.map { item ->
            val s = watched[item.id]
            when {
                item.own -> Story(item.id, "HQ", here, LaneTone.Unknown, null, item.waiting, toWork = true)
                s == null -> Story(item.id, initials(item.agent), item.title.ifBlank { item.agent.ifBlank { fallbackName } }, LaneTone.Unknown, null, item.waiting, toWork = true)
                else -> {
                    val line = Lanes.lineFor(ui.lanes, s.harness, now)
                    Story(s.id, initials(s.harness), SessionsReducer.name(s, fallbackName), line.tone, line.leftPercent, item.waiting)
                }
            }
        }
    }

    /** The folder a helper works in, last part only, without a trailing slash. */
    fun folder(s: WatchedSession): String = s.cwd.trimEnd('/').substringAfterLast('/').trim()

    private const val MIN_SLIVER = 0.04f
}
