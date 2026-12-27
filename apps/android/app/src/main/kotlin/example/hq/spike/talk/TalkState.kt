package example.hq.spike.talk

import org.json.JSONObject

/** Where a talk is. [Setup] is before the first and between two. */
enum class TalkPhase { Setup, Opening, On, Closing, Over }

enum class TalkMood { Listening, Thinking, Speaking }

data class TalkSaid(val owner: Boolean, val text: String)

/** Work a talk handed to HQ. [came] is null while HQ is at it. */
data class TalkJob(val id: String, val words: String, val came: String? = null)

/** One talk as the screen shows it, built from what HQ tells: the same rules as the Mac's window (`apps/desktop/ui/src/talk/state.ts`). */
data class TalkState(
    val phase: TalkPhase = TalkPhase.Setup,
    val id: String? = null,
    val mood: TalkMood = TalkMood.Listening,
    val muted: Boolean = false,
    val offRecord: Boolean = false,
    val level: Int = 0,
    val lines: List<TalkSaid> = emptyList(),
    /** What the person is saying now. */
    val partial: String = "",
    /** What HQ is saying now. */
    val saying: String = "",
    val looking: String = "",
    val jobs: List<TalkJob> = emptyList(),
    /** What went wrong while the talk goes on: `no_answer`, `no_hq` or `not_handed`. */
    val slip: String? = null,
    /** How it ended: `saved`, `nothing`, `not_saved`, `failed`, `broke_off` or, when it never began, the reason after `no:`. */
    val how: String? = null,
    /** With `failed`, a [TalkTrouble]. */
    val why: String? = null,
) {
    /** What HQ tells, applied. A line this app does not know changes nothing. */
    fun take(o: JSONObject): TalkState = when (o.optString("show")) {
        "ready" -> if (phase == TalkPhase.Opening) copy(phase = TalkPhase.On) else this
        // An answer nobody heard any of leaves no line, so what was being said goes with it.
        "state" -> when (o.optString("state")) {
            "thinking" -> copy(mood = TalkMood.Thinking, saying = "", level = 0)
            "speaking" -> copy(mood = TalkMood.Speaking, level = 0)
            else -> copy(mood = TalkMood.Listening, saying = "", level = 0)
        }
        "partial" -> copy(partial = o.optString("text"), slip = null)
        "line" -> {
            val said = TalkSaid(o.optString("who") == "owner", o.optString("text"))
            if (said.owner) copy(lines = lines + said, partial = "", looking = "") else copy(lines = lines + said, saying = "", looking = "")
        }
        "saying" -> copy(saying = listOf(saying, o.optString("text")).filter { it.isNotEmpty() }.joinToString(" "))
        "looking" -> copy(looking = o.optString("words"))
        "handed" -> o.optJSONObject("job")?.let { copy(jobs = jobs + TalkJob(it.optString("id"), it.optString("words"))) } ?: this
        "dropped" -> copy(jobs = jobs.filterNot { it.id == o.optString("job") })
        "news" -> copy(jobs = jobs.map { if (it.id == o.optString("job")) it.copy(came = o.optString("came")) else it })
        "muted" -> copy(muted = o.optBoolean("on"), level = 0)
        "off_record" -> copy(offRecord = o.optBoolean("on"))
        "note" -> copy(slip = o.optString("note"))
        "closing" -> copy(phase = TalkPhase.Closing, partial = "", level = 0)
        "ended" -> o.optJSONObject("how").let { over(it?.optString("how") ?: "nothing", it?.optString("why")?.ifEmpty { null }) }
        else -> this
    }

    fun over(how: String, why: String? = null) = copy(phase = TalkPhase.Over, how = how, why = why, saying = "", partial = "", level = 0)
}

/** How long answers lately took to begin, in milliseconds: numbers only, kept on the phone. */
object TalkUsual {
    private const val KEPT = 200
    private const val TOLD = 50
    /** Fewer say nothing. */
    private const val ENOUGH = 5

    data class Usual(val half: Long, val most: Long)

    fun add(kept: String, total: Long): String = (read(kept) + total).takeLast(KEPT).joinToString(",")

    fun of(kept: String): Usual? {
        val latest = read(kept).takeLast(TOLD).sorted()
        if (latest.size < ENOUGH) return null
        return Usual(latest[(latest.size - 1) / 2], latest[(latest.size * 9 + 9) / 10 - 1])
    }

    private fun read(kept: String) = kept.split(',').mapNotNull { it.toLongOrNull() }
}
