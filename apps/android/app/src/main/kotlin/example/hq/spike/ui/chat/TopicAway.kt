package example.hq.spike.ui.chat

import example.hq.spike.data.Instants
import example.hq.spike.data.TopicItem

/** When the owner came back to the app after a while away; the fold line is drawn for as long as it stands. */
data class AwayReturn(val leftAt: Long, val now: Long, val busy: Boolean = false)

/** The topics that folded while the owner was away: how many, for how long they were gone, and the events that put those folds back. */
data class AwayFolds(
    val topics: Int,
    val away: Long,
    /** One per fold, without repeats. Empty when the server did not say which events made the folds. */
    val undoEvents: List<Long>,
    /** Every fold of this return has an event, so Undo can put all of them back. */
    val undoable: Boolean,
    /** The newest card folded in this return: the line stands right under it. */
    val afterItem: String,
)

/** "Away 1 h 04 min. Folded into 3 topics." (board T-Phone-Away). Port of the web's `lib/awayCard.ts`. */
object TopicAway {
    /** Away for less than this and nothing is worth a line. */
    const val MIN_MS = 30 * 60 * 1000L

    /** The folds of a return at [now]: cards folded after [leftAt]. Null when the owner was not away long enough or nothing folded. */
    fun folds(items: List<TopicItem>, leftAt: Long?, now: Long): AwayFolds? {
        if (leftAt == null || now - leftAt < MIN_MS) return null
        val folded = LinkedHashMap<String, Long?>()
        var last: String? = null
        for (item in items) {
            if (item !is TopicItem.Card) continue
            val at = Instants.parse(item.foldedAt)?.toEpochMilli() ?: continue
            if (at <= leftAt) continue
            folded[item.topic.id] = item.undoEvent
            last = item.itemId
        }
        if (folded.isEmpty() || last == null) return null
        val events = folded.values.filterNotNull().distinct()
        return AwayFolds(folded.size, now - leftAt, events, events.isNotEmpty() && folded.values.all { it != null }, last)
    }

    /** Hours and minutes of a stretch, never fewer than one minute. Seconds are not shown. */
    fun hoursAndMinutes(ms: Long): Pair<Int, Int> {
        val total = Math.max(1L, Math.round(ms / 60_000.0)).toInt()
        return total / 60 to total % 60
    }
}
