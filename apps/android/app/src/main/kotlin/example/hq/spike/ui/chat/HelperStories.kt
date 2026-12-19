package example.hq.spike.ui.chat

import example.hq.spike.data.WatchedSession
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

    /** One circle per helper that runs now, in the order the chat lists them; an ended helper has none. */
    fun stories(ui: SessionsUi, fallbackName: String, now: Instant = Instant.now()): List<Story> = ui.live.map { s ->
        val line = Lanes.lineFor(ui.lanes, s.harness, now)
        Story(s.id, initials(s.harness), SessionsReducer.name(s, fallbackName), line.tone, line.leftPercent, s.needsAnswer)
    }

    /** The folder a helper works in, last part only, without a trailing slash. */
    fun folder(s: WatchedSession): String = s.cwd.trimEnd('/').substringAfterLast('/').trim()

    private const val MIN_SLIVER = 0.04f
}
