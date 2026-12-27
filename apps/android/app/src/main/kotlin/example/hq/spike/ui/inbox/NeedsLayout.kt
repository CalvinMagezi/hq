package example.hq.spike.ui.inbox

import example.hq.spike.data.Instants

/** A helper request is cleared in bulk only after this long: the phone cannot see whether its helper still runs, and HQ's own tidy uses the same day. */
const val HELPER_CLEAR_AFTER_HOURS = 24L

/** The helper requests among what waits. They never ask for the owner; the history offers to clear the old ones. */
object NeedsLayout {
    /** The helper requests old enough to clear in bulk. */
    fun oldHelpers(cards: List<InboxCard>, now: java.time.Instant = java.time.Instant.now()): List<InboxCard> {
        val cutoff = now.minus(java.time.Duration.ofHours(HELPER_CLEAR_AFTER_HOURS))
        return cards.filter { c -> c.fromHelpers && Instants.parse(c.createdAt)?.let { it.isBefore(cutoff) } == true }
    }
}
