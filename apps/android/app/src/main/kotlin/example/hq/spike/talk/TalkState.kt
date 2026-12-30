package example.hq.spike.talk

import org.json.JSONArray
import org.json.JSONObject

/** Where a talk is. [Setup] is before the first and between two. */
enum class TalkPhase { Setup, Opening, On, Closing, Over }

enum class TalkMood { Listening, Thinking, Speaking }

data class TalkSaid(val owner: Boolean, val text: String)

/** Work a talk handed to HQ. [came] is null while HQ is at it. */
data class TalkJob(val id: String, val words: String, val came: String? = null)

/** Something in HQ that waits for the owner. With a [question] one of its [options] (id and words) answers it; anything else is allowed on its own card. */
data class TalkCard(val id: String, val title: String, val about: String, val question: String?, val options: List<Pair<String, String>>, val declines: Boolean)

/** The notes of a plan being thought through, as HQ last wrote them. */
data class TalkPlan(val about: String = "", val goal: String = "", val decided: List<String> = emptyList(), val steps: List<String> = emptyList(), val open: List<String> = emptyList()) {
    val isEmpty: Boolean get() = goal.isEmpty() && decided.isEmpty() && steps.isEmpty() && open.isEmpty()

    companion object {
        fun of(o: JSONObject?): TalkPlan {
            fun all(key: String) = o?.optJSONArray(key)?.let { a -> List(a.length()) { a.optString(it) } }.orEmpty()
            return TalkPlan(o?.optString("about").orEmpty(), o?.optString("goal").orEmpty(), all("decided"), all("steps"), all("open"))
        }
    }
}

/** A model of a provider's that may answer while no computer lends one. [who] gets the words. */
data class TalkModel(val id: String, val model: String, val who: String)

/** Whether one may, which, and the ones there are. Kept by HQ, not by this phone's app. */
data class TalkAway(val on: Boolean, val picked: String?, val models: List<TalkModel>) {
    val now: TalkModel? get() = models.firstOrNull { it.id == picked } ?: models.firstOrNull()

    companion object {
        fun of(o: JSONObject): TalkAway {
            val all = o.optJSONArray("models") ?: JSONArray()
            val models = (0 until all.length()).mapNotNull { all.optJSONObject(it) }.map { TalkModel(it.optString("id"), it.optString("model"), it.optString("who")) }
            return TalkAway(o.optBoolean("cloud"), if (o.isNull("model")) null else o.optString("model"), models)
        }
    }
}

/** One talk as the screen shows it, built from what HQ tells: the same rules as the Mac's window (`apps/desktop/ui/src/talk/state.ts`). */
data class TalkState(
    val phase: TalkPhase = TalkPhase.Setup,
    val id: String? = null,
    /** The provider whose model answers, when no computer lent one. */
    val cloud: String? = null,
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
    /** What waits and came up in this talk or was named in it, the named first. */
    val cards: List<TalkCard> = emptyList(),
    /** How many waited before and were not named. */
    val older: Int = 0,
    /** Whether a plan is being thought through, and its notes. */
    val planning: Boolean = false,
    val plan: TalkPlan = TalkPlan(),
    /** What went wrong while the talk goes on: `no_answer`, `no_line`, `no_hq` or `not_handed`. */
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
        "waiting" -> waiting(o)
        "muted" -> copy(muted = o.optBoolean("on"), level = 0)
        "off_record" -> copy(offRecord = o.optBoolean("on"))
        "plan" -> copy(planning = o.optBoolean("on"), plan = TalkPlan.of(o.optJSONObject("plan")))
        "note" -> copy(slip = o.optString("note"))
        "closing" -> copy(phase = TalkPhase.Closing, partial = "", level = 0)
        "ended" -> o.optJSONObject("how").let { over(it?.optString("how") ?: "nothing", it?.optString("why")?.ifEmpty { null }) }
        else -> this
    }

    private fun waiting(o: JSONObject): TalkState {
        val all = o.optJSONArray("cards").objects()
        val named = o.optJSONArray("named")?.let { ids -> List(ids.length()) { ids.optString(it) } }.orEmpty()
        val shown = all.filter { it.optBoolean("new") || it.optString("id") in named }.sortedBy { it.optString("id") !in named }
        return copy(cards = shown.map(::card), older = all.size - shown.size)
    }

    private fun card(o: JSONObject): TalkCard {
        val question = o.optJSONObject("question")
        val options = question?.optJSONArray("options").objects().map { it.optString("id") to it.optString("label") }
        return TalkCard(o.optString("id"), o.optString("title"), o.optString("about"), question?.optString("text"), options, o.optBoolean("declines"))
    }

    private fun JSONArray?.objects(): List<JSONObject> = if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

    fun over(how: String, why: String? = null) = copy(phase = TalkPhase.Over, how = how, why = why, saying = "", partial = "", level = 0)
}

/** How long answers lately took to begin, in milliseconds: numbers only, kept on the phone. */
object TalkUsual {
    private const val KEPT = 200
    private const val TOLD = 50
    /** Fewer say nothing. */
    private const val ENOUGH = 5

    data class Usual(val half: Long, val most: Long, val parts: Parts? = null)

    /** Where the wait usually goes: hearing that the person has finished, HQ's answer, and making its first sound. */
    data class Parts(val hear: Long, val think: Long, val voice: Long)

    fun add(kept: String, total: Long): String = (read(kept) + total).takeLast(KEPT).joinToString(",")

    fun of(kept: String): Usual? {
        val latest = read(kept).takeLast(TOLD).sorted()
        if (latest.size < ENOUGH) return null
        return Usual(latest[(latest.size - 1) / 2], latest[(latest.size * 9 + 9) / 10 - 1])
    }

    fun addParts(kept: String, waits: TalkWaits): String =
        (kept.split(',').filter { it.isNotEmpty() } + "${waits.turn + waits.words}:${waits.think}:${waits.voice}").takeLast(TOLD).joinToString(",")

    /** The middle one of each part. */
    fun parts(kept: String): Parts? {
        val all = kept.split(',').map { one -> one.split(':').mapNotNull { it.toLongOrNull() } }.filter { it.size == 3 }
        if (all.size < ENOUGH) return null
        val (hear, think, voice) = List(3) { i -> all.map { it[i] }.sorted()[(all.size - 1) / 2] }
        return Parts(hear, think, voice)
    }

    private fun read(kept: String) = kept.split(',').mapNotNull { it.toLongOrNull() }
}
